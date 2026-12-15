//! Tests the audio player without the app: runs a script of steps on the real AudioEngine,
//! silently (volume 0), printing every event with its time. Use it with
//! `tools/audio/song_server.py` (a local server that can misbehave on purpose) and
//! `ZOTIFY_TEST_CAPTURE` + `tools/audio/verify.py`. Steps (one per argument):
//!   load:KEY:START_MS:play|pause:URL   lineup:KEY:URL   clearlineup   next   pause   resume
//!   seek:MS   pos   wait:MS   rest   stop   volume:PERCENT   settled
use std::rc::Rc;
use std::time::Instant;

use zotify_core::playback::engine::{AudioEngine, Listener};
use zrt::rt;

struct Log(Instant);

impl Log {
    fn say(&self, what: String) {
        println!("{:>7.3} {what}", self.0.elapsed().as_secs_f64());
    }
}

impl Listener for Log {
    fn on_started(&self, key: i64, followed_on: bool) {
        self.say(format!("started {key} followed_on {followed_on}"));
    }
    fn on_loaded(&self, duration_ms: i64) {
        self.say(format!("loaded {duration_ms} ms"));
    }
    fn on_failed(&self, key: i64, reason: String) {
        self.say(format!("FAILED {key}: {reason}"));
    }
    fn on_idle(&self) {
        self.say("idle".into());
    }
    fn on_paused_changed(&self, paused: bool) {
        self.say(format!("paused {paused}"));
    }
    fn on_buffering_changed(&self, buffering: bool) {
        self.say(format!("buffering {buffering}"));
    }
    fn on_position_jumped(&self) {
        self.say("jumped".into());
    }
}

fn main() {
    let steps: Vec<String> = std::env::args().skip(1).collect();
    rt::block_on(async move {
        let t0 = Instant::now();
        let log = Rc::new(Log(t0));
        let engine = AudioEngine::new(Some(0));
        let listener: Rc<dyn Listener> = log.clone();
        engine.set_listener(Rc::downgrade(&listener));
        for step in steps {
            let parts: Vec<&str> = step.splitn(5, ':').collect();
            // URLs have colons: load:KEY:START:play|pause:URL and lineup:KEY:URL.
            match parts[0] {
                "load" => {
                    let ok = engine.load(parts[1].parse().unwrap(), parts[4], parts[2].parse().unwrap(), parts[3] == "play");
                    log.say(format!("load {} -> {ok}", parts[1]));
                }
                "lineup" => {
                    let url = step.splitn(3, ':').nth(2).unwrap();
                    engine.line_up(parts[1].parse().unwrap(), url);
                    log.say(format!("lined up {}", parts[1]));
                }
                "clearlineup" => engine.clear_line_up(),
                "next" => log.say(format!("next -> {}", engine.play_lined_up())),
                "pause" => engine.set_paused(true),
                "resume" => engine.set_paused(false),
                "seek" => engine.seek_to(parts[1].parse().unwrap()),
                "pos" => log.say(format!("position {:?} (current {})", engine.position_ms(), engine.current_key())),
                "wait" => rt::sleep_ms(parts[1].parse().unwrap()).await,
                "rest" => engine.rest(),
                "stop" => engine.stop(),
                "volume" => engine.set_volume(parts[1].parse().unwrap()),
                "settled" => log.say(format!("settled {}", engine.settled())),
                "status" => {
                    let threads = std::fs::read_dir("/proc/self/task").map(|d| d.count()).unwrap_or(0);
                    let fds = std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0);
                    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                    let rss: Vec<&str> = status.lines().filter(|l| l.starts_with("VmRSS") || l.starts_with("RssAnon")).collect();
                    log.say(format!("threads {threads}, fds {fds}, {}", rss.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")));
                }
                other => log.say(format!("unknown step {other}")),
            }
        }
        engine.stop();
        engine.rest();
        rt::sleep_ms(300).await;
        log.say(format!("end, settled {}", engine.settled()));
        drop(listener);
    });
}
