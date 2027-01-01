import 'dart:convert';
import 'dart:ffi' as ffi;
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:fl_clash/common/print.dart';
import 'package:fl_clash/enum/enum.dart';

typedef _UpdateNative = ffi.Int32 Function(ffi.Pointer<ffi.Uint8>, ffi.IntPtr);
typedef _UpdateDart = int Function(ffi.Pointer<ffi.Uint8>, int);

typedef _PollNative = ffi.IntPtr Function(ffi.Pointer<ffi.Uint8>, ffi.IntPtr);
typedef _PollDart = int Function(ffi.Pointer<ffi.Uint8>, int);

typedef _CloseNative = ffi.Void Function();
typedef _CloseDart = void Function();

/// Thin `dart:ffi` binding to the native Windows floating overlay in `bridge.dll`.
class FloatingWindowBridge {
  FloatingWindowBridge._();

  static final FloatingWindowBridge instance = FloatingWindowBridge._();

  static const int _pollBufferBytes = 4096;

  bool _attemptedLoad = false;
  _UpdateDart? _updateFn;
  _PollDart? _pollFn;
  _CloseDart? _closeFn;

  bool get isAvailable {
    if (!Platform.isWindows) {
      return false;
    }
    _ensureLoaded();
    return _updateFn != null;
  }

  void _ensureLoaded() {
    if (_attemptedLoad) {
      return;
    }
    _attemptedLoad = true;
    try {
      final lib = ffi.DynamicLibrary.open('bridge.dll');
      _updateFn = lib.lookupFunction<_UpdateNative, _UpdateDart>(
        'flclash_floating_update',
      );
      _pollFn = lib.lookupFunction<_PollNative, _PollDart>(
        'flclash_floating_poll_events',
      );
      _closeFn = lib.lookupFunction<_CloseNative, _CloseDart>(
        'flclash_floating_close',
      );
    } catch (error) {
      commonPrint.log(
        'floating window bridge unavailable: $error',
        logLevel: LogLevel.warning,
      );
    }
  }

  void update(Map<String, Object?> payload) {
    if (!isAvailable) {
      return;
    }
    final updateFn = _updateFn;
    if (updateFn == null) {
      return;
    }
    final encoded = utf8.encode(jsonEncode(payload));
    final ptr = calloc<ffi.Uint8>(encoded.length);
    try {
      ptr.asTypedList(encoded.length).setAll(0, encoded);
      updateFn(ptr, encoded.length);
    } finally {
      calloc.free(ptr);
    }
  }

  Map<String, dynamic>? pollEvents() {
    if (!isAvailable) {
      return null;
    }
    final pollFn = _pollFn;
    if (pollFn == null) {
      return null;
    }
    final ptr = calloc<ffi.Uint8>(_pollBufferBytes);
    try {
      final written = pollFn(ptr, _pollBufferBytes);
      if (written <= 0) {
        return null;
      }
      final raw = utf8.decode(ptr.asTypedList(written));
      final decoded = jsonDecode(raw);
      return decoded is Map<String, dynamic> ? decoded : null;
    } catch (error) {
      commonPrint.log(
        'floating window event decode failed: $error',
        logLevel: LogLevel.warning,
      );
      return null;
    } finally {
      calloc.free(ptr);
    }
  }

  void close() {
    if (!Platform.isWindows || !_attemptedLoad) {
      return;
    }
    _closeFn?.call();
  }
}

final floatingWindowBridge = FloatingWindowBridge.instance;
