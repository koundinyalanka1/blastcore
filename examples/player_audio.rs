//! Replay a short clip through the public threaded player.
//! Input is a UTF-8 file with one local content path per line. No saves
//! are written. A silent clip cannot show whether old sound leaked.
use blastcore::genesis::io::button;
use blastcore::player::Player;
use std::path::Path;
use std::time::Duration;

fn advance(player: &Player, count: u64, buttons: u16) {
    let target = player.frame_count() + count;
    player.set_buttons(0, buttons);
    player.stop_at(Some(target));
    player.start();
    assert!(
        player.wait_frames(target, Duration::from_secs(60)),
        "player stalled at frame {target}"
    );
    assert_eq!(player.frame_count(), target);
}

fn pull(player: &Player, rate: u32) -> Vec<i16> {
    // Longer than the old 256 ms queue. Ask for stereo pairs and
    // prefill with a sentinel to detect incomplete writes.
    let pairs = rate as usize * 3 / 10;
    let mut pcm = vec![123; pairs * 2];
    assert_eq!(player.read_audio(&mut pcm), pairs);
    pcm
}

struct Clip {
    frame: u64,
    state: Vec<u8>,
    frames: u64,
    buttons: u16,
}

fn play(player: &Player, clip: &Clip) {
    player.set_fast_forward(true);
    assert!(player.load_state(&clip.state));
    advance(player, clip.frames, clip.buttons);
}

fn movement(frame: u64) -> u16 {
    let block = frame / 30;
    match block % 12 {
        7 => button::START,
        8 => 0,
        9 => button::A,
        10 => button::C | button::UP,
        _ if block.is_multiple_of(2) => button::B | button::RIGHT,
        _ => button::LEFT,
    }
}

// Some 8-bit titles wait for a fresh press after the title screen.
fn taps(frame: u64) -> u16 {
    let mut keys = 0;
    if frame > 300 && frame % 90 < 6 {
        keys |= if (frame / 90).is_multiple_of(2) {
            button::C
        } else {
            button::B
        };
    }
    if frame >= 600 && frame % 120 < 60 {
        let directions = [button::UP, button::DOWN, button::LEFT, button::RIGHT];
        keys |= directions[(frame / 120 % 4) as usize];
    }
    keys
}

// Three frames fit in the 64 ms queue at both PAL and NTSC rates.
// Keep one state per 30 frames and reconstruct the exact clip start
// from it if any of the ten pulls contains sound.
fn scan(player: &Player, input: fn(u64) -> u16) -> Option<Clip> {
    for start in (0..3600).step_by(30) {
        let state = player.save_state();
        for frame in (start..start + 30).step_by(3) {
            let buttons = input(frame);
            advance(player, 3, buttons);
            if pull(player, 48_000).iter().any(|&x| x != 0) {
                assert!(player.load_state(&state));
                for at in (start..frame).step_by(3) {
                    advance(player, 3, input(at));
                }
                return Some(Clip {
                    frame,
                    state: player.save_state(),
                    frames: 3,
                    buttons,
                });
            }
        }
    }
    None
}

fn find_clip(player: &Player) -> Clip {
    player.set_audio_rate(48_000);
    player.set_fast_forward(true);
    let boot = player.save_state();
    advance(player, 300, 0);
    advance(player, 6, button::START);
    advance(player, 54, 0);
    loop {
        let scene = Clip {
            frame: player.frame_count(),
            state: player.save_state(),
            frames: 6,
            buttons: button::RIGHT | button::B,
        };
        play(player, &scene);
        if pull(player, 48_000).iter().any(|&x| x != 0) {
            return scene;
        }
        if scene.frame >= 1560 {
            for input in [movement, taps] {
                assert!(player.load_state(&boot));
                if let Some(clip) = scan(player, input) {
                    return clip;
                }
            }
            return scene;
        }
        advance(player, 114, 0);
    }
}

fn check(path: &Path, system_dir: &Path) {
    let player = Player::open(path, system_dir, None)
        .unwrap_or_else(|| panic!("cannot open {}", path.display()));
    let title = path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .replace(['\t', '\n', '\r'], " ");
    let scene = find_clip(&player);
    let frame = scene.frame;
    for rate in [44_100, 48_000] {
        player.set_audio_rate(rate);
        play(&player, &scene);
        let reference = pull(&player, rate);
        let pairs = reference
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|&&s| s != [0; 2])
            .count();
        for transition in ["load", "reset", "device", "normal speed"] {
            play(&player, &scene);
            match transition {
                "load" => assert!(player.load_state(&scene.state)),
                "reset" => player.reset(),
                "device" => {
                    player.set_audio_rate(0);
                    player.set_audio_rate(rate);
                }
                _ => player.set_fast_forward(false),
            }
            // The emulation thread is still stopped at the requested
            // boundary. Any PCM here must be from the previous timeline.
            let stale = pull(&player, rate);
            assert!(
                stale.iter().all(|&x| x == 0),
                "{title} at {rate} Hz retained old audio after {transition}"
            );
            play(&player, &scene);
            assert!(
                pull(&player, rate) == reference,
                "{title} at {rate} Hz changed on replay after {transition}"
            );
        }
        println!("{title}\t{frame}\t{rate}\t{pairs}\t0\t4\t{}", scene.frames);
    }
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let list = args
        .next()
        .expect("usage: player_audio ROM_LIST [SYSTEM_DIR]");
    let dir = args.next().unwrap_or_else(|| ".".into());
    let games = std::fs::read_to_string(list)?;
    let mut paths = games.lines().filter(|s| !s.trim().is_empty()).peekable();
    assert!(paths.peek().is_some(), "empty content list");
    println!("game\tframe\trate_hz\tnonzero_pairs\tstale_samples\tmatched_replays\tclip_frames");
    for path in paths {
        check(Path::new(path), Path::new(&dir));
    }
    Ok(())
}
