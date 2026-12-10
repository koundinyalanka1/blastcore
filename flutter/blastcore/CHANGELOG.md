## Unreleased

* `SegaPlayer.close` unloads a RetroAchievements game on the player and detaches views still showing it, and waits for their platform calls before freeing the player. Before, a `SegaView` disposed just before `close` could detach a freed player.
* Android: stopping audio waits for a stream reopen started by a device change.
* A `SegaView` writes battery saves when the app is paused, and saves are replaced through a temporary file so an interrupted write keeps the previous one.
* Player C API: clearing a callback waits for a call still running, and a netplay guest no longer writes the host's battery RAM over its own save.

## 0.1.0

* Threaded player over dart:ffi, GPU texture output, AAudio/AVAudioEngine audio, local multiplayer and RetroAchievements.
