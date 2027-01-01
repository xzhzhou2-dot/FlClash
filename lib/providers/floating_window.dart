import 'dart:async';
import 'dart:convert';

import 'package:fl_clash/common/print.dart';
import 'package:fl_clash/enum/enum.dart';
import 'package:fl_clash/models/floating_window.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

const _floatingWindowStorageKey = 'floating_window_config';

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

  Future<void> _load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final raw = prefs.getString(_floatingWindowStorageKey);
      if (raw == null || _dirtyBeforeLoad || !ref.mounted) {
        return;
      }
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        state = FloatingWindowConfig.fromJson(decoded);
      }
    } catch (error) {
      commonPrint.log(
        'load floating window config failed: $error',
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
    update(
      (current) => FloatingWindowConfig(enabled: current.enabled),
    );
  }

  Future<void> _save(FloatingWindowConfig config) async {
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(
        _floatingWindowStorageKey,
        jsonEncode(config.toJson()),
      );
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
