import 'dart:async';

import 'package:fl_clash/common/common.dart';
import 'package:fl_clash/common/floating_window_bridge.dart';
import 'package:fl_clash/core/core.dart';
import 'package:fl_clash/enum/enum.dart';
import 'package:fl_clash/models/floating_window.dart';
import 'package:fl_clash/models/models.dart';
import 'package:fl_clash/providers/floating_window.dart';
import 'package:fl_clash/providers/providers.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Drives the lightweight native Windows floating overlay from live Core
/// traffic streams, even while the main FlClash window is hidden to the tray.
class FloatingWindowManager extends ConsumerStatefulWidget {
  const FloatingWindowManager({super.key, required this.child});

  final Widget child;

  @override
  ConsumerState<FloatingWindowManager> createState() =>
      _FloatingWindowManagerState();
}

class _FloatingWindowManagerState extends ConsumerState<FloatingWindowManager> {
  static const int _historyLength = 16;

  StreamSubscription<TrafficSample>? _allTrafficSub;
  StreamSubscription<TrafficSample>? _proxyTrafficSub;
  Timer? _pollTimer;

  int _speedUp = 0;
  int _speedDown = 0;
  int _totalUp = 0;
  int _totalDown = 0;
  int _proxyUp = 0;
  int _proxyDown = 0;
  final List<double> _historyDown = List<double>.filled(
    _historyLength,
    0,
    growable: true,
  );
  final List<double> _historyUp = List<double>.filled(
    _historyLength,
    0,
    growable: true,
  );

  bool _watchingAll = false;
  bool _watchingProxy = false;

  @override
  void initState() {
    super.initState();
    if (!system.isWindows) {
      return;
    }

    ref.listenManual(floatingWindowConfigProvider, (_, _) {
      _syncStreams();
      _pushSnapshot();
    }, fireImmediately: true);

    ref.listenManual(coreStatusProvider, (_, status) {
      if (status != CoreStatus.connected) {
        _speedUp = 0;
        _speedDown = 0;
      }
      _syncStreams();
      _pushSnapshot();
    });

    ref.listenManual(
      patchClashConfigProvider.select((s) => (s.tun.enable, s.mode)),
      (_, _) => _pushSnapshot(),
    );

    ref.listenManual(groupsProvider, (_, _) => _pushSnapshot());
    ref.listenManual(selectedMapProvider, (_, _) => _pushSnapshot());
    ref.listenManual(loadedLocaleProvider, (_, _) => _pushSnapshot());
  }

  void _syncStreams() {
    if (!system.isWindows) {
      return;
    }
    final config = ref.read(floatingWindowConfigProvider);
    final connected = ref.read(coreStatusProvider) == CoreStatus.connected;

    if (!config.enabled) {
      _stopAllStreams();
      _pollTimer?.cancel();
      _pollTimer = null;
      return;
    }

    _pollTimer ??= Timer.periodic(
      const Duration(milliseconds: 250),
      (_) => _pollNativeEvents(),
    );

    final needAll =
        connected &&
        (config.showSpeed || config.showTotal || config.showSparkline);
    final needProxy = connected && config.showProxyTotal;

    if (needAll && !_watchingAll) {
      _watchingAll = true;
      _allTrafficSub = ref
          .read(coreHandlerProvider)
          .api
          .watchTraffic(intervalMs: 1000, onlyProxy: false)
          .listen(
            (sample) {
              _speedUp = sample.up;
              _speedDown = sample.down;
              _totalUp = sample.totalUp;
              _totalDown = sample.totalDown;
              _historyDown
                ..removeAt(0)
                ..add(sample.down.toDouble());
              _historyUp
                ..removeAt(0)
                ..add(sample.up.toDouble());
              _pushSnapshot();
            },
            onError: (Object error) => commonPrint.log(
              'floating all traffic feed error: ${compactError(error)}',
              logLevel: coreFailureLogLevel(error),
            ),
          );
    } else if (!needAll && _watchingAll) {
      _watchingAll = false;
      unawaited(_allTrafficSub?.cancel());
      _allTrafficSub = null;
    }

    if (needProxy && !_watchingProxy) {
      _watchingProxy = true;
      _proxyTrafficSub = ref
          .read(coreHandlerProvider)
          .api
          .watchTraffic(intervalMs: 1000, onlyProxy: true)
          .listen(
            (sample) {
              _proxyUp = sample.totalUp;
              _proxyDown = sample.totalDown;
              _pushSnapshot();
            },
            onError: (Object error) => commonPrint.log(
              'floating proxy traffic feed error: ${compactError(error)}',
              logLevel: coreFailureLogLevel(error),
            ),
          );
    } else if (!needProxy && _watchingProxy) {
      _watchingProxy = false;
      unawaited(_proxyTrafficSub?.cancel());
      _proxyTrafficSub = null;
    }
  }

  void _stopAllStreams() {
    _watchingAll = false;
    _watchingProxy = false;
    unawaited(_allTrafficSub?.cancel());
    unawaited(_proxyTrafficSub?.cancel());
    _allTrafficSub = null;
    _proxyTrafficSub = null;
  }

  void _pollNativeEvents() {
    if (!mounted) {
      return;
    }
    final events = floatingWindowBridge.pollEvents();
    if (events == null) {
      return;
    }
    if (events['openMain'] == true) {
      unawaited(windowPort?.show());
    }
    final notifier = ref.read(floatingWindowConfigProvider.notifier);
    notifier.update((current) {
      return current.copyWith(
        enabled: events['hide'] == true ? false : null,
        x: events['x'] is num ? (events['x'] as num).toInt() : null,
        y: events['y'] is num ? (events['y'] as num).toInt() : null,
        scale: events['scale'] is num ? (events['scale'] as num).toInt() : null,
        layout: events.containsKey('layout')
            ? FloatingWindowLayout.fromWire(events['layout'])
            : null,
        theme: events.containsKey('theme')
            ? FloatingWindowTheme.fromWire(events['theme'])
            : null,
        style: events.containsKey('style')
            ? FloatingWindowStyle.fromWire(events['style'])
            : null,
        locked: events['locked'] is bool ? events['locked'] as bool : null,
        clickThrough: events['clickThrough'] is bool
            ? events['clickThrough'] as bool
            : null,
      );
    });
  }

  String _resolveActiveNodeName() {
    final mode = ref.read(patchClashConfigProvider.select((s) => s.mode));
    if (mode == Mode.direct) {
      return 'DIRECT';
    }
    final groups = ref.read(groupsProvider);
    if (groups.isEmpty) {
      return '';
    }
    final selectedMap = ref.read(selectedMapProvider);
    final byName = {for (final g in groups) g.name: g};

    Group? start;
    if (mode == Mode.global) {
      start = byName['GLOBAL'] ?? groups.first;
    } else {
      start = groups.firstWhere(
        (g) => g.hidden != true && g.name != 'GLOBAL',
        orElse: () => groups.first,
      );
    }

    var currentName = selectedMap[start.name] ?? start.now ?? '';
    for (var depth = 0; depth < 6; depth++) {
      final nested = byName[currentName];
      if (nested == null) {
        break;
      }
      final next = selectedMap[nested.name] ?? nested.now ?? '';
      if (next.isEmpty || next == currentName) {
        break;
      }
      currentName = next;
    }
    return currentName;
  }

  bool _isZhLocale() {
    final locale = ref.read(loadedLocaleProvider);
    if (locale != null) {
      return locale.languageCode.toLowerCase().startsWith('zh');
    }
    return WidgetsBinding.instance.platformDispatcher.locale.languageCode
        .toLowerCase()
        .startsWith('zh');
  }

  void _pushSnapshot() {
    if (!system.isWindows || !mounted) {
      return;
    }
    final config = ref.read(floatingWindowConfigProvider);
    if (!config.enabled) {
      floatingWindowBridge.update(const {'visible': false});
      return;
    }
    final tunEnabled = ref.read(
      patchClashConfigProvider.select((s) => s.tun.enable),
    );
    final running = ref.read(coreStatusProvider) == CoreStatus.connected;

    floatingWindowBridge.update({
      'visible': true,
      'layout': config.layout.wireValue,
      'theme': config.theme.wireValue,
      'style': config.style.wireValue,
      'scale': config.scale,
      'opacity': config.opacity,
      'x': config.x,
      'y': config.y,
      'locked': config.locked,
      'clickThrough': config.clickThrough,
      'snapToEdge': config.snapToEdge,
      'doubleClickOpen': config.doubleClickOpen,
      'showSpeed': config.showSpeed,
      'showTotal': config.showTotal,
      'showProxyTotal': config.showProxyTotal,
      'showSparkline': config.showSparkline,
      'showTun': config.showTun,
      'showNode': config.showNode,
      'zh': _isZhLocale(),
      'tunEnabled': tunEnabled,
      'running': running,
      'nodeName': config.showNode ? _resolveActiveNodeName() : '',
      'speedUp': _speedUp,
      'speedDown': _speedDown,
      'totalUp': _totalUp,
      'totalDown': _totalDown,
      'proxyUp': _proxyUp,
      'proxyDown': _proxyDown,
      'historyDown': _historyDown,
      'historyUp': _historyUp,
    });
  }

  @override
  void dispose() {
    _stopAllStreams();
    _pollTimer?.cancel();
    if (system.isWindows) {
      floatingWindowBridge.close();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
