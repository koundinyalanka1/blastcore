## Unreleased

* `SegaPlayer.close` unloads a RetroAchievements game on the player and detaches views still showing it, and waits for their platform calls before freeing the player. Before, a `SegaView` disposed just before `close` could detach a freed player.
* Android: stopping audio waits for a stream reopen started by a device change.
* A `SegaView` writes battery saves when the app is paused, and saves are replaced through a temporary file so an interrupted write keeps the previous one.
* Player C API: clearing a callback waits for a call still running, and a netplay guest no longer writes the host's battery RAM over its own save.
* Netplay compares the game as loaded (the whole ROM, or a Sega CD's BIOS and a sample of its disc) instead of the first MiB of the file, under protocol version 2, and a UDP host also listens on IPv6.
* A rejected netplay guest learns why (`SegaNetStatus.rejection`; `smp_net_info.reject` in the C API): another protocol version, another game, a full session, players already taken, or a state that did not load.
* iOS: audio starts again after an interruption (a call, Siri, an alarm), a route or format change (headphones, Bluetooth, AirPlay) or a media services reset, at the output's new rate. Output buffers longer than 4,096 frames are filled whole.

## 0.1.0

* Threaded player over dart:ffi, GPU texture output, AAudio/AVAudioEngine audio, local multiplayer and RetroAchievements.
