//! Native Windows floating traffic overlay hosted inside the lightweight
//! `FlClashHost` background daemon (~8-10 MB RAM total), so closing the main
//! Flutter window frees ~210 MB of UI memory while the overlay stays alive.

mod window;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use tokio::sync::mpsc::unbounded_channel;

use self::window::{
    LayoutKind, OverlayController, OverlayData, StyleKind, ThemeKind, WindowEvent,
};
use super::app::Asked;
use super::control::Engine;
use super::feed::REOPEN_AFTER;
use crate::relay::Caller;
use crate::settings::Settings;

const CONFIG_FILE: &str = "floating_window.json";
const HISTORY_LEN: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct FloatingConfig {
    pub enabled: bool,
    pub layout: String,
    pub theme: String,
    pub style: String,
    pub scale: i32,
    pub opacity: i32,
    pub x: i32,
    pub y: i32,
    pub locked: bool,
    pub click_through: bool,
    pub snap_to_edge: bool,
    pub double_click_open: bool,
    pub show_speed: bool,
    pub show_total: bool,
    pub show_proxy_total: bool,
    pub show_sparkline: bool,
    pub show_tun: bool,
    pub show_node: bool,
}

impl Default for FloatingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            layout: "compact".into(),
            theme: "mild_glass".into(),
            style: "mono".into(),
            scale: 100,
            opacity: 96,
            x: -1,
            y: -1,
            locked: false,
            click_through: true,
            snap_to_edge: true,
            double_click_open: true,
            show_speed: true,
            show_total: true,
            show_proxy_total: true,
            show_sparkline: true,
            show_tun: true,
            show_node: false,
        }
    }
}

#[derive(Deserialize)]
struct TrafficSample {
    #[serde(default)]
    up: u64,
    #[serde(default)]
    down: u64,
    #[serde(rename = "totalUp", default)]
    total_up: u64,
    #[serde(rename = "totalDown", default)]
    total_down: u64,
}

#[derive(Clone, Default)]
struct TrafficState {
    speed_up: u64,
    speed_down: u64,
    total_up: u64,
    total_down: u64,
    proxy_up: u64,
    proxy_down: u64,
    history_down: Vec<f32>,
    history_up: Vec<f32>,
}

#[derive(Default)]
struct NodeTracker {
    order: Vec<String>,
    now: HashMap<String, String>,
    hidden: HashSet<String>,
}

impl NodeTracker {
    fn apply_snapshot(&mut self, value: &Json) {
        self.order.clear();
        self.now.clear();
        self.hidden.clear();
        self.apply_delta(value);
    }

    fn apply_delta(&mut self, value: &Json) {
        if let Some(removed) = value.get("removed").and_then(Json::as_array) {
            for name in removed.iter().filter_map(Json::as_str) {
                self.now.remove(name);
                self.hidden.remove(name);
            }
        }
        if let Some(order) = value.get("order").and_then(Json::as_array) {
            self.order = order
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect();
        }
        if let Some(groups) = value.get("groups").and_then(Json::as_array) {
            for group in groups {
                let Some(name) = group.get("name").and_then(Json::as_str) else {
                    continue;
                };
                if let Some(now) = group.get("now").and_then(Json::as_str) {
                    self.now.insert(name.to_owned(), now.to_owned());
                }
                if group.get("hidden").and_then(Json::as_bool) == Some(true) {
                    self.hidden.insert(name.to_owned());
                } else {
                    self.hidden.remove(name);
                }
            }
        }
    }

    fn active_node(&self, mode: &str) -> String {
        if mode == "direct" {
            return "DIRECT".into();
        }
        if self.order.is_empty() {
            return String::new();
        }
        let start = if mode == "global" {
            self.order
                .iter()
                .find(|name| name.as_str() == "GLOBAL")
                .or_else(|| self.order.first())
        } else {
            self.order
                .iter()
                .find(|name| name.as_str() != "GLOBAL" && !self.hidden.contains(name.as_str()))
                .or_else(|| self.order.first())
        };
        let Some(start) = start else {
            return String::new();
        };
        let mut current = self.now.get(start).cloned().unwrap_or_default();
        for _ in 0..6 {
            let Some(next) = self.now.get(&current) else {
                break;
            };
            if next.is_empty() || next == &current {
                break;
            }
            current = next.clone();
        }
        current
    }
}

pub(super) fn start(engine: &Arc<Engine>, data_dir: PathBuf) {
    let task = run(engine.clone(), data_dir);
    engine.spawn(task);
}

fn load_config(path: &Path) -> Option<FloatingConfig> {
    let raw = fs::read_to_string(path).ok()?;
    let mut cfg: FloatingConfig = serde_json::from_str(&raw).ok()?;
    cfg.scale = cfg.scale.clamp(75, 145);
    cfg.opacity = cfg.opacity.clamp(30, 100);
    Some(cfg)
}

fn save_config(path: &Path, cfg: &FloatingConfig) -> Option<SystemTime> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(cfg).ok()?;
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, path).or_else(|_| fs::copy(&tmp, path).map(|_| ()));
        let _ = fs::remove_file(&tmp);
    }
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn is_zh_locale(engine: &Engine, settings: Option<&Settings>) -> bool {
    let locale = settings
        .map(|s| s.app().text("locale").to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| engine.sources.language.borrow().clone());
    match locale {
        Some(code) => code.to_ascii_lowercase().starts_with("zh"),
        None => true,
    }
}

async fn run(engine: Arc<Engine>, data_dir: PathBuf) {
    let config_path = data_dir.join(CONFIG_FILE);
    let (ev_tx, mut ev_rx) = unbounded_channel::<WindowEvent>();
    let controller = OverlayController::new(ev_tx);

    let mut config = load_config(&config_path).unwrap_or_default();
    let mut last_mtime = fs::metadata(&config_path).ok().and_then(|m| m.modified().ok());

    let mut closing = engine.closing.subscribe();
    let mut settings_rx = engine.sources.settings.subscribe();
    let mut language_rx = engine.sources.language.subscribe();
    let mut look_rx = engine.core.run().shown().look();
    let mut sessions_rx = engine.sources.relay.sessions();

    let (traffic_tx, mut traffic_rx) = unbounded_channel::<(bool, TrafficSample)>();
    let (node_tx, mut node_rx) = unbounded_channel::<(bool, Json)>();

    let mut all_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut proxy_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut node_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut current_session: u64 = 0;

    let mut traffic = TrafficState {
        history_down: vec![0.0; HISTORY_LEN],
        history_up: vec![0.0; HISTORY_LEN],
        ..TrafficState::default()
    };
    let mut nodes = NodeTracker::default();

    let push_window = |ctrl: &OverlayController,
                       cfg: &FloatingConfig,
                       tr: &TrafficState,
                       nd: &NodeTracker,
                       eng: &Engine| {
        let settings_guard = eng.sources.settings.borrow();
        let settings = settings_guard.as_ref().map(|(s, _)| s);
        let tun_enabled = settings.is_some_and(Settings::asks_for_tun);
        let mode = settings
            .and_then(|s| s.patch()["mode"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "rule".into());
        let zh = is_zh_locale(eng, settings);
        let look = eng.core.run().shown().look().borrow().clone();
        let running = look.started_at.is_some() && !look.suspended;

        let data = OverlayData {
            visible: cfg.enabled,
            layout: LayoutKind::from_str(&cfg.layout),
            theme: ThemeKind::from_str(&cfg.theme),
            style: StyleKind::from_str(&cfg.style),
            scale: cfg.scale,
            opacity: cfg.opacity,
            x: cfg.x,
            y: cfg.y,
            locked: cfg.locked,
            click_through: cfg.click_through,
            snap_to_edge: cfg.snap_to_edge,
            double_click_open: cfg.double_click_open,
            show_speed: cfg.show_speed,
            show_total: cfg.show_total,
            show_proxy_total: cfg.show_proxy_total,
            show_sparkline: cfg.show_sparkline,
            show_tun: cfg.show_tun,
            show_node: cfg.show_node,
            zh,
            tun_enabled,
            running,
            node_name: if cfg.show_node {
                nd.active_node(&mode)
            } else {
                String::new()
            },
            speed_up: tr.speed_up,
            speed_down: tr.speed_down,
            total_up: tr.total_up,
            total_down: tr.total_down,
            proxy_up: tr.proxy_up,
            proxy_down: tr.proxy_down,
            history_down: tr.history_down.clone(),
            history_up: tr.history_up.clone(),
        };
        ctrl.update(data);
    };

    let sync_streams = |cfg: &FloatingConfig,
                        eng: &Arc<Engine>,
                        session: &mut u64,
                        all_t: &mut Option<tokio::task::JoinHandle<()>>,
                        proxy_t: &mut Option<tokio::task::JoinHandle<()>>,
                        node_t: &mut Option<tokio::task::JoinHandle<()>>,
                        tr_tx: &tokio::sync::mpsc::UnboundedSender<(bool, TrafficSample)>,
                        nd_tx: &tokio::sync::mpsc::UnboundedSender<(bool, Json)>| {
        let look = eng.core.run().shown().look().borrow().clone();
        let running = look.started_at.is_some() && !look.suspended;
        let next_session = *eng.sources.relay.sessions().borrow();
        let session_changed = next_session != *session;
        if session_changed {
            *session = next_session;
            if let Some(h) = all_t.take() {
                h.abort();
            }
            if let Some(h) = proxy_t.take() {
                h.abort();
            }
            if let Some(h) = node_t.take() {
                h.abort();
            }
        }

        let caller = if cfg.enabled && running {
            eng.sources.relay.caller()
        } else {
            None
        };

        let need_all = caller.is_some() && (cfg.show_speed || cfg.show_total || cfg.show_sparkline);
        let need_proxy = caller.is_some() && cfg.show_proxy_total;
        let need_node = caller.is_some() && cfg.show_node;

        if need_all {
            if all_t.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
                if let Some(core) = caller.clone() {
                    let tx = tr_tx.clone();
                    let eng_c = eng.clone();
                    *all_t = Some(tokio::spawn(watch_traffic(core, false, eng_c, tx)));
                }
            }
        } else if let Some(h) = all_t.take() {
            h.abort();
        }

        if need_proxy {
            if proxy_t.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
                if let Some(core) = caller.clone() {
                    let tx = tr_tx.clone();
                    let eng_c = eng.clone();
                    *proxy_t = Some(tokio::spawn(watch_traffic(core, true, eng_c, tx)));
                }
            }
        } else if let Some(h) = proxy_t.take() {
            h.abort();
        }

        if need_node {
            if node_t.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
                if let Some(core) = caller {
                    let tx = nd_tx.clone();
                    let eng_c = eng.clone();
                    *node_t = Some(tokio::spawn(watch_proxies(core, eng_c, tx)));
                }
            }
        } else if let Some(h) = node_t.take() {
            h.abort();
        }
    };

    sync_streams(
        &config,
        &engine,
        &mut current_session,
        &mut all_task,
        &mut proxy_task,
        &mut node_task,
        &traffic_tx,
        &node_tx,
    );
    push_window(&controller, &config, &traffic, &nodes, &engine);

    let mut file_tick = tokio::time::interval(Duration::from_millis(350));
    file_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            Ok(()) = closing.changed() => {
                if *closing.borrow() {
                    break;
                }
            }
            Some(event) = ev_rx.recv() => {
                if handle_window_event(&engine, &config_path, &mut config, &mut last_mtime, event) {
                    sync_streams(
                        &config,
                        &engine,
                        &mut current_session,
                        &mut all_task,
                        &mut proxy_task,
                        &mut node_task,
                        &traffic_tx,
                        &node_tx,
                    );
                    push_window(&controller, &config, &traffic, &nodes, &engine);
                }
            }
            Some((only_proxy, sample)) = traffic_rx.recv() => {
                if only_proxy {
                    traffic.proxy_up = sample.total_up;
                    traffic.proxy_down = sample.total_down;
                } else {
                    traffic.speed_up = sample.up;
                    traffic.speed_down = sample.down;
                    traffic.total_up = sample.total_up;
                    traffic.total_down = sample.total_down;
                    if traffic.history_down.len() >= HISTORY_LEN {
                        traffic.history_down.remove(0);
                    }
                    traffic.history_down.push(sample.down as f32);
                    if traffic.history_up.len() >= HISTORY_LEN {
                        traffic.history_up.remove(0);
                    }
                    traffic.history_up.push(sample.up as f32);
                }
                push_window(&controller, &config, &traffic, &nodes, &engine);
            }
            Some((is_snapshot, json)) = node_rx.recv() => {
                if is_snapshot {
                    nodes.apply_snapshot(&json);
                } else {
                    nodes.apply_delta(&json);
                }
                push_window(&controller, &config, &traffic, &nodes, &engine);
            }
            Ok(()) = settings_rx.changed() => {
                push_window(&controller, &config, &traffic, &nodes, &engine);
            }
            Ok(()) = language_rx.changed() => {
                push_window(&controller, &config, &traffic, &nodes, &engine);
            }
            Ok(()) = look_rx.changed() => {
                let look = look_rx.borrow_and_update().clone();
                if look.started_at.is_none() || look.suspended {
                    traffic.speed_up = 0;
                    traffic.speed_down = 0;
                }
                sync_streams(
                    &config,
                    &engine,
                    &mut current_session,
                    &mut all_task,
                    &mut proxy_task,
                    &mut node_task,
                    &traffic_tx,
                    &node_tx,
                );
                push_window(&controller, &config, &traffic, &nodes, &engine);
            }
            Ok(()) = sessions_rx.changed() => {
                sessions_rx.borrow_and_update();
                sync_streams(
                    &config,
                    &engine,
                    &mut current_session,
                    &mut all_task,
                    &mut proxy_task,
                    &mut node_task,
                    &traffic_tx,
                    &node_tx,
                );
                push_window(&controller, &config, &traffic, &nodes, &engine);
            }
            _ = file_tick.tick() => {
                let mtime = fs::metadata(&config_path).ok().and_then(|m| m.modified().ok());
                if mtime != last_mtime {
                    last_mtime = mtime;
                    if let Some(loaded) = load_config(&config_path) {
                        if loaded != config {
                            let reset_pos = loaded.x < 0 && loaded.y < 0;
                            config = loaded;
                            if reset_pos {
                                controller.reset_position();
                            }
                            sync_streams(
                                &config,
                                &engine,
                                &mut current_session,
                                &mut all_task,
                                &mut proxy_task,
                                &mut node_task,
                                &traffic_tx,
                                &node_tx,
                            );
                            push_window(&controller, &config, &traffic, &nodes, &engine);
                        }
                    }
                }
            }
        }
    }

    if let Some(h) = all_task.take() {
        h.abort();
    }
    if let Some(h) = proxy_task.take() {
        h.abort();
    }
    if let Some(h) = node_task.take() {
        h.abort();
    }
    controller.close();
}

fn handle_window_event(
    engine: &Arc<Engine>,
    config_path: &Path,
    config: &mut FloatingConfig,
    last_mtime: &mut Option<SystemTime>,
    event: WindowEvent,
) -> bool {
    match event {
        WindowEvent::OpenMain => {
            engine.tell_app(Asked::ShowWindow);
            false
        }
        WindowEvent::Hide => {
            config.enabled = false;
            *last_mtime = save_config(config_path, config);
            true
        }
        WindowEvent::Moved { x, y } => {
            config.x = x;
            config.y = y;
            *last_mtime = save_config(config_path, config);
            false
        }
        WindowEvent::Scaled(scale) => {
            config.scale = scale.clamp(75, 145);
            *last_mtime = save_config(config_path, config);
            false
        }
        WindowEvent::SetLayout(layout) => {
            config.layout = layout.as_str().to_owned();
            *last_mtime = save_config(config_path, config);
            true
        }
        WindowEvent::SetTheme(theme) => {
            config.theme = theme.as_str().to_owned();
            *last_mtime = save_config(config_path, config);
            true
        }
        WindowEvent::SetStyle(style) => {
            config.style = style.as_str().to_owned();
            *last_mtime = save_config(config_path, config);
            true
        }
        WindowEvent::SetLock {
            locked,
            click_through,
        } => {
            config.locked = locked;
            config.click_through = click_through;
            *last_mtime = save_config(config_path, config);
            true
        }
    }
}

async fn watch_traffic(
    core: Caller,
    only_proxy: bool,
    engine: Arc<Engine>,
    tx: tokio::sync::mpsc::UnboundedSender<(bool, TrafficSample)>,
) {
    let params = format!(r#"{{"intervalMs":1000,"onlyProxy":{only_proxy}}}"#);
    loop {
        let opened = core.call("traffic.watch", &params);
        match opened.opened::<TrafficSample>().await {
            Ok((first, mut later)) => {
                if let Some(sample) = first {
                    if tx.send((only_proxy, sample)).is_err() {
                        return;
                    }
                }
                while let Some(batch) = later.next::<TrafficSample>().await {
                    if let Some(sample) = batch.into_iter().last() {
                        if tx.send((only_proxy, sample)).is_err() {
                            return;
                        }
                    }
                }
            }
            Err(error) => engine.log(&format!("floating traffic.watch: {error}")),
        }
        if !core.may_reopen(REOPEN_AFTER).await {
            return;
        }
    }
}

async fn watch_proxies(
    core: Caller,
    engine: Arc<Engine>,
    tx: tokio::sync::mpsc::UnboundedSender<(bool, Json)>,
) {
    loop {
        let opened = core.call("proxy.watch", "{}");
        match opened.opened::<Json>().await {
            Ok((first, mut later)) => {
                if let Some(snapshot) = first {
                    if tx.send((true, snapshot)).is_err() {
                        return;
                    }
                }
                while let Some(batch) = later.next::<Json>().await {
                    for delta in batch {
                        if tx.send((false, delta)).is_err() {
                            return;
                        }
                    }
                }
            }
            Err(error) => engine.log(&format!("floating proxy.watch: {error}")),
        }
        if !core.may_reopen(REOPEN_AFTER).await {
            return;
        }
    }
}
