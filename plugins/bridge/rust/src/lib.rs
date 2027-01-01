pub mod api;
mod app_icon;
#[cfg(desktop)]
mod blank;
#[cfg(feature = "blocking")]
mod blocking;
mod device;
mod editor;
mod embedded;
#[cfg(desktop)]
mod entry;
#[cfg(target_os = "windows")]
mod floating;
mod fonts;
mod frb_generated;
mod launch;
mod running;
#[cfg(target_os = "android")]
mod service;
mod window;
