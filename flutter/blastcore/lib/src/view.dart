import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'buttons.dart';
import 'lifecycle.dart';
import 'player.dart';

/// Shows a [SegaPlayer]'s video in a GPU-composited [Texture], keeps the
/// console aspect ratio, and maps gamepads, TV remotes and keyboards to
/// [SegaView.user] (use [SegaPlayer.bindControllers] for one gamepad per
/// player). Touches drive the pointer (Pico pen, tablets).
class SegaView extends StatefulWidget {
  const SegaView({
    super.key,
    required this.player,
    this.autofocus = true,
    this.filterQuality = FilterQuality.none,
    this.aspectRatio = 4 / 3,
    this.extraButtons = 0,
    this.user = 0,
  });

  /// Player whose buttons this view's keyboard/focus input drives.
  final int user;

  final SegaPlayer player;
  final bool autofocus;

  /// [FilterQuality.none] keeps pixels sharp; [FilterQuality.low] smooths.
  final FilterQuality filterQuality;

  /// Display aspect ratio (4:3 on a TV); `null` uses square pixels.
  final double? aspectRatio;

  /// Extra buttons held in addition to keys (e.g. from an on-screen pad).
  final int extraButtons;

  @override
  State<SegaView> createState() => _SegaViewState();
}

class _SegaViewState extends State<SegaView> with SingleTickerProviderStateMixin {
  static const _channel = MethodChannel('blastcore');
  int? _texture;

  /// The player [_texture] is attached to.
  late final SegaPlayer _player = widget.player;
  (int, int) _size = (0, 0);
  late final Ticker _ticker = createTicker(_tick);
  final _held = <LogicalKeyboardKey>{};

  @override
  void initState() {
    super.initState();
    _attach();
  }

  Future<void> _attach() async {
    final links = PlayerLinks.of(_player);
    if (_player.isClosed || links.closing) return;
    final (w, h) = _player.videoSize;
    final id = await links.attach(_player, w == 0 ? 320 : w, h == 0 ? 224 : h);
    if (id == null) return;
    if (!mounted || links.closing) {
      await links.detach(id);
      return;
    }
    setState(() => _texture = id);
    _ticker.start();
  }

  void _tick(Duration _) {
    if (widget.player.isClosed) return;
    final size = widget.player.videoSize;
    if (size != _size && size.$1 > 0) {
      _channel.invokeMethod('resize', {'texture': _texture, 'width': size.$1, 'height': size.$2});
      setState(() => _size = size);
    }
  }

  @override
  void didUpdateWidget(SegaView old) {
    super.didUpdateWidget(old);
    _sendButtons();
  }

  @override
  void dispose() {
    _ticker.dispose();
    final id = _texture;
    // The player's close waits for this detach.
    if (id != null) PlayerLinks.of(_player).detach(id);
    super.dispose();
  }

  void _sendButtons() {
    if (widget.player.isClosed) return;
    var mask = widget.extraButtons;
    for (final k in _held) {
      mask |= SegaButtons.keyMap[k] ?? 0;
    }
    widget.player.setButtons(widget.user, mask);
  }

  KeyEventResult _onKey(FocusNode _, KeyEvent e) {
    if (!SegaButtons.keyMap.containsKey(e.logicalKey)) return KeyEventResult.ignored;
    if (e is KeyUpEvent) {
      _held.remove(e.logicalKey);
    } else {
      _held.add(e.logicalKey);
    }
    _sendButtons();
    return KeyEventResult.handled;
  }

  void _pointer(PointerEvent e, Size box, bool pressed) {
    if (widget.player.isClosed) return;
    int scale(double v, double max) => ((v / max * 2 - 1).clamp(-1.0, 1.0) * 0x7fff).round();
    widget.player.setPointer(scale(e.localPosition.dx, box.width), scale(e.localPosition.dy, box.height), pressed);
  }

  @override
  Widget build(BuildContext context) {
    final (w, h) = _size;
    final ratio = widget.aspectRatio ?? (h == 0 ? 4 / 3 : w / h);
    final texture = _texture;
    return Focus(
      autofocus: widget.autofocus,
      onKeyEvent: _onKey,
      child: Center(
        child: AspectRatio(
          aspectRatio: ratio,
          child: LayoutBuilder(
            builder: (context, c) => Listener(
              onPointerDown: (e) => _pointer(e, c.biggest, true),
              onPointerMove: (e) => _pointer(e, c.biggest, true),
              onPointerUp: (e) => _pointer(e, c.biggest, false),
              child: texture == null
                  ? const SizedBox.expand()
                  : Texture(textureId: texture, filterQuality: widget.filterQuality),
            ),
          ),
        ),
      ),
    );
  }
}
