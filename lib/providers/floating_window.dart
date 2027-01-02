import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:fl_clash/common/path.dart';
import 'package:fl_clash/common/print.dart';
import 'package:fl_clash/enum/enum.dart';
import 'package:fl_clash/models/floating_window.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path/path.dart' as p;
import 'package:shared_preferences/shared_preferences.dart';

const _floatingWindowFileName = 'floating_window.json';
const _legacyStorageKey = 'floating_window_config';

class FloatingWindowConfigNotifier extends Notifier<FloatingWindowConfig> {
  var _loaded = false;
  var _dirtyBeforeLoad = false;

  @override
  FloatingWindowConfig build() {
    if (!_loaded) {
      _loaded = true;
      unawaited(_load());
    }
    return const FloatingWindowConfig();
  }

  Future<File> _configFile() async {
    final dir = await appPath.dataDirPath;
    return File(p.join(dir, _floatingWindowFileName));
  }

  Future<void> _load() async {
    try {
      final file = await _configFile();
      if (await file.exists()) {
        final raw = await file.readAsString();
        if (_dirtyBeforeLoad || !ref.mounted) {
          return;
        }
        final decoded = jsonDecode(raw);
        if (decoded is Map<String, dynamic>) {
          state = FloatingWindowConfig.fromJson(decoded);
          return;
        }
      }

      // One-time migration from earlier SharedPreferences-based builds.
      final prefs = await SharedPreferences.getInstance();
      final legacy = prefs.getString(_legacyStorageKey);
      if (legacy != null && !_dirtyBeforeLoad && ref.mounted) {
        final decoded = jsonDecode(legacy);
        if (decoded is Map<String, dynamic>) {
          final migrated = FloatingWindowConfig.fromJson(decoded);
          state = migrated;
          unawaited(_save(migrated));
        }
      }
    } catch (error) {
      commonPrint.log(
        'load floating window config failed: $error',
        logLevel: LogLevel.warning,
      );
    }
  }

  /// Refreshes state from the shared `floating_window.json` written by
  /// `FlClashHost` (e.g. after dragging, resizing, or right-click menu edits).
  Future<void> reload() async {
    try {
      final file = await _configFile();
      if (!await file.exists() || !ref.mounted) {
        return;
      }
      final raw = await file.readAsString();
      if (!ref.mounted) {
        return;
      }
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        final next = FloatingWindowConfig.fromJson(decoded);
        if (next != state) {
          state = next;
        }
      }
    } catch (error) {
      commonPrint.log(
        'reload floating window config failed: $error',
        logLevel: LogLevel.warning,
      );
    }
  }

  void update(
    FloatingWindowConfig Function(FloatingWindowConfig current) transform,
  ) {
    _dirtyBeforeLoad = true;
    final next = transform(state);
    if (next == state) {
      return;
    }
    state = next;
    unawaited(_save(next));
  }

  void resetPosition() {
    update((current) => current.copyWith(x: -1, y: -1));
  }

  void resetAll() {
    update((current) => FloatingWindowConfig(enabled: current.enabled));
  }

  Future<void> _save(FloatingWindowConfig config) async {
    try {
      final file = await _configFile();
      await file.parent.create(recursive: true);
      final tmp = File('${file.path}.tmp');
      await tmp.writeAsString(jsonEncode(config.toJson()), flush: true);
      try {
        await tmp.rename(file.path);
      } catch (_) {
        await file.writeAsString(jsonEncode(config.toJson()), flush: true);
        if (await tmp.exists()) {
          await tmp.delete();
        }
      }
    } catch (error) {
      commonPrint.log(
        'save floating window config failed: $error',
        logLevel: LogLevel.warning,
      );
    }
  }
}

final floatingWindowConfigProvider =
    NotifierProvider<FloatingWindowConfigNotifier, FloatingWindowConfig>(
      FloatingWindowConfigNotifier.new,
    );
