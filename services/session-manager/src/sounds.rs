//! The sounds for what happens: which one, and when it is better to stay silent. Every program of Doma only says what has
//! happened, and this is the one place that plays anything.
//!
//! | Rule | Why |
//! | --- | --- |
//! | Never two at once. What matters more ends the other one, and anything else is left out | A dock with eight devices is one sound |
//! | Nothing before the sign-in, on a virtual screen, in a preview or in a window for development | It would come from a computer whose desktop it isn't about |
//! | Nothing small over a film or a game in full screen | Nobody wants to hear there that the Trash is empty |
//! | Behind the lock screen only what is wrong | Nobody can answer there |
//! | Nothing after the computer has woken up, for a moment | The devices come back, and nobody has plugged them in |
//!
//! At rest there is no connection to PipeWire. Each sound has one of its own, for as long as it is heard.

use doma_platform::sound::{Clip, loudspeaker_within};
use doma_profile::{SoundChoice, SoundEvent};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

/// After one has begun, the next one has to wait for so long, however short the first one was.
const APART: Duration = Duration::from_secs(1);
/// PipeWire starts together with the session. After this time, nobody remembers signing in.
const SOUND_STARTS_WITHIN: Duration = Duration::from_secs(10);
/// Somebody's own sound for signing out can be longer. The computer goes down all the same.
const LEAVES_WITHIN: Duration = Duration::from_secs(3);

/// What else is going on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Around {
    pub locked: bool,
    /// A window covers a whole display.
    pub full_screen: bool,
    /// Doma has no such switch yet. Whoever adds it only has to say so here.
    pub do_not_disturb: bool,
}

/// How much it matters. Something may only end what matters less.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Weight {
    /// Nice to know.
    Small,
    /// Somebody has to answer something, or has just come.
    Ask,
    /// Something is wrong.
    Alarm,
    /// The last one.
    Leave,
}

fn weight(event: SoundEvent) -> Weight {
    match event {
        SoundEvent::Notification
        | SoundEvent::Plugged
        | SoundEvent::Unplugged
        | SoundEvent::Trash
        | SoundEvent::Locked
        | SoundEvent::Unlocked => Weight::Small,
        SoundEvent::Question | SoundEvent::Warning | SoundEvent::Start => Weight::Ask,
        SoundEvent::Wrong | SoundEvent::BatteryLow => Weight::Alarm,
        SoundEvent::Leave => Weight::Leave,
    }
}

/// Whether this may be heard, if nothing else is.
fn suits(event: SoundEvent, around: Around) -> bool {
    let weight = weight(event);
    if around.do_not_disturb && weight != Weight::Alarm {
        return false;
    }
    if around.full_screen && weight == Weight::Small {
        return false;
    }
    // Its own sound comes when it is there already.
    !around.locked || weight >= Weight::Alarm || event == SoundEvent::Locked
}

/// Something to hear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound {
    pub event: SoundEvent,
    /// The file that somebody has chosen, or else that of Doma.
    pub own: Option<PathBuf>,
    pub domas: PathBuf,
    /// 100 is as loud as it was made.
    pub percent: u8,
}

type Playing = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// Whoever can be heard. The answer ends together with the sound, and the sound with the answer.
pub trait Player: Send + Sync {
    fn play(&self, sound: Sound) -> Playing;
}

/// The loudspeaker in use.
pub struct Loudspeaker;

impl Player for Loudspeaker {
    fn play(&self, sound: Sound) -> Playing {
        Box::pin(async move {
            let clip = {
                let sound = sound.clone();
                tokio::task::spawn_blocking(move || read(&sound))
                    .await
                    .map_err(|e| e.to_string())??
            };
            if sound.event == SoundEvent::Start && !loudspeaker_within(SOUND_STARTS_WITHIN).await {
                return Err("there is no loudspeaker".into());
            }
            let played = clip.play(sound.percent).await;
            played.map_err(|e| e.to_string())
        })
    }
}

fn read(sound: &Sound) -> Result<Clip, String> {
    if let Some(own) = &sound.own {
        match Clip::read(own) {
            Ok(clip) => return Ok(clip),
            Err(why) => tracing::warn!("{} {why}. Doma plays its own.", own.display()),
        }
    }
    let read = Clip::read(&sound.domas);
    read.map_err(|why| format!("{} {why}", sound.domas.display()))
}

/// Writes into a file what would be heard, one name on each line. For a virtual screen, where nobody is.
pub struct Notes(pub PathBuf);

impl Player for Notes {
    fn play(&self, sound: Sound) -> Playing {
        use std::io::Write;
        let mut line = sound.event.name().to_owned();
        if let Some(own) = &sound.own {
            let name = own.file_name().unwrap_or_default();
            line = format!("{line} {}", name.to_string_lossy());
        }
        let file = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&self.0);
        let written = file.and_then(|mut file| writeln!(file, "{line} {}%", sound.percent));
        Box::pin(async move { written.map_err(|e| e.to_string()) })
    }
}

struct Heard {
    weight: Weight,
    begun: Instant,
    task: JoinHandle<()>,
}

pub struct Sounds {
    /// `None`: nothing is ever heard here.
    player: Option<Arc<dyn Player>>,
    /// The folder of the profile, for sounds of one's own.
    profile: PathBuf,
    pub wishes: doma_profile::Sounds,
    last: Option<Heard>,
}

impl Sounds {
    pub fn new(player: Option<Arc<dyn Player>>, profile: PathBuf) -> Sounds {
        Sounds {
            player,
            profile,
            wishes: doma_profile::Sounds::default(),
            last: None,
        }
    }

    /// Something has happened. Returns whether it is heard. `build`: whose sounds these are.
    pub fn happened(
        &mut self,
        event: SoundEvent,
        around: Around,
        build: &Path,
        now: Instant,
    ) -> bool {
        let Some(player) = self.player.clone().filter(|_| self.wishes.on) else {
            return false;
        };
        let Some(sound) = self.sound(event, self.wishes.of(event), build) else {
            return false;
        };
        if !suits(event, around) {
            tracing::debug!("silent about {}: {around:?}", event.name());
            return false;
        }
        let weight = weight(event);
        if let Some(last) = &self.last {
            let over = last.task.is_finished() && now >= last.begun + APART;
            if !over && weight <= last.weight {
                tracing::debug!("silent about {}: something else is heard", event.name());
                return false;
            }
            last.task.abort();
        }
        let task = tokio::spawn(async move {
            if let Err(why) = player.play(sound).await {
                tracing::info!("no sound for {}: {why}", event.name());
            }
        });
        self.last = Some(Heard {
            weight,
            begun: now,
            task,
        });
        true
    }

    /// For the button **Play**: this choice, whatever else is going on and even if all sounds are off. The answer comes when it
    /// has been heard.
    pub fn play(
        &self,
        event: SoundEvent,
        choice: &SoundChoice,
        build: &Path,
    ) -> impl Future<Output = Result<(), String>> + Send + use<> {
        let sound = self.sound(event, choice, build);
        let playing = self.player.clone().zip(sound);
        async move {
            match playing {
                Some((player, sound)) => player.play(sound).await,
                None => Ok(()),
            }
        }
    }

    fn sound(&self, event: SoundEvent, choice: &SoundChoice, build: &Path) -> Option<Sound> {
        let own = match choice {
            SoundChoice::Doma => None,
            SoundChoice::None => return None,
            SoundChoice::File(file) => Some(self.profile.join(file)),
        };
        Some(Sound {
            event,
            own,
            domas: build
                .join("share/doma/sounds")
                .join(format!("{}.wav", event.name())),
            percent: self.wishes.volume.min(100),
        })
    }

    /// Lets the sound for leaving end, if there is one.
    pub async fn finish(&mut self) {
        if let Some(mut last) = self.last.take_if(|last| last.weight == Weight::Leave) {
            let ends = tokio::time::Instant::from_std(last.begun + LEAVES_WITHIN);
            let _ = tokio::time::timeout_at(ends, &mut last.task).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::sync::Semaphore;

    /// Remembers what it plays, and goes on with it until the test ends it.
    struct Stage {
        heard: Mutex<Vec<Sound>>,
        ends: Arc<Semaphore>,
    }

    impl Player for Stage {
        fn play(&self, sound: Sound) -> Playing {
            self.heard.lock().unwrap().push(sound);
            let ends = self.ends.clone();
            Box::pin(async move {
                ends.acquire().await.unwrap().forget();
                Ok(())
            })
        }
    }

    struct Room {
        stage: Arc<Stage>,
        sounds: Sounds,
        now: Instant,
        around: Around,
    }

    impl Room {
        fn new() -> Room {
            let stage = Arc::new(Stage {
                heard: Mutex::default(),
                ends: Arc::new(Semaphore::new(0)),
            });
            Room {
                sounds: Sounds::new(Some(stage.clone()), "/home/ada/.config/doma".into()),
                stage,
                now: Instant::now(),
                around: Around::default(),
            }
        }

        /// Also lets the task begin.
        async fn hears(&mut self, event: SoundEvent) -> bool {
            let build = Path::new("/build");
            let heard = self.sounds.happened(event, self.around, build, self.now);
            tokio::task::yield_now().await;
            heard
        }

        /// The sound is over, and so much time has gone by since it began.
        async fn later(&mut self, by: Duration) {
            self.stage.ends.add_permits(1);
            while self
                .sounds
                .last
                .as_ref()
                .is_some_and(|last| !last.task.is_finished())
            {
                tokio::task::yield_now().await;
            }
            self.now += by;
        }
    }

    use SoundEvent::*;

    #[tokio::test]
    async fn never_two_at_once_and_what_matters_more_wins() {
        let mut room = Room::new();
        assert!(room.hears(Plugged).await);
        // A dock has more than one device.
        assert!(!room.hears(Plugged).await);
        assert!(!room.hears(Unplugged).await);
        // It is over, but it was in the same second.
        room.later(Duration::from_millis(600)).await;
        assert!(!room.hears(Notification).await);
        assert!(room.hears(Question).await);
        assert!(!room.hears(Warning).await);
        assert!(room.hears(Wrong).await);
        assert!(!room.hears(BatteryLow).await);
        assert!(room.hears(Leave).await);
        assert!(!room.hears(Leave).await);
        // More than a second, but the sound still goes on.
        room.now += Duration::from_secs(5);
        assert!(!room.hears(Question).await);
        room.later(Duration::ZERO).await;
        assert!(room.hears(Question).await);
    }

    #[tokio::test]
    async fn small_ones_stay_out_of_a_film_and_behind_the_lock_screen() {
        let suit = |around: Around| -> Vec<SoundEvent> {
            let all = SoundEvent::ALL.into_iter();
            all.filter(|event| suits(*event, around)).collect()
        };
        assert_eq!(suit(Around::default()).len(), 12);
        let film = Around {
            full_screen: true,
            ..Around::default()
        };
        assert_eq!(
            suit(film),
            [Question, Warning, BatteryLow, Start, Leave, Wrong]
        );
        let locked = Around {
            locked: true,
            ..Around::default()
        };
        assert_eq!(suit(locked), [BatteryLow, Locked, Leave, Wrong]);
        let quiet = Around {
            do_not_disturb: true,
            ..Around::default()
        };
        assert_eq!(suit(quiet), [BatteryLow, Wrong]);
    }

    #[tokio::test]
    async fn the_profile_says_what_is_heard_and_how_loud() {
        let mut room = Room::new();
        room.sounds.wishes = serde_json::from_value(serde_json::json!({
            "volume": 40, "trash": "none", "question": "assets/ding.wav",
        }))
        .unwrap();
        assert!(!room.hears(Trash).await);
        assert!(room.hears(Question).await);
        let heard = room.stage.heard.lock().unwrap().pop().unwrap();
        let sound = Sound {
            event: Question,
            own: Some("/home/ada/.config/doma/assets/ding.wav".into()),
            domas: "/build/share/doma/sounds/question.wav".into(),
            percent: 40,
        };
        assert_eq!(heard, sound);
        room.later(APART).await;
        room.sounds.wishes.on = false;
        assert!(!room.hears(Wrong).await);
        // Whoever presses Play wants to hear it all the same.
        room.stage.ends.add_permits(1);
        let play = room
            .sounds
            .play(Trash, &SoundChoice::Doma, Path::new("/build"));
        play.await.unwrap();
        assert_eq!(room.stage.heard.lock().unwrap().pop().unwrap().event, Trash);
        // Before the sign-in there is nobody to play it.
        let mut nobody = Sounds::new(None, PathBuf::new());
        assert!(!nobody.happened(Wrong, Around::default(), Path::new("/"), room.now));
    }

    #[tokio::test]
    async fn nothing_waits_longer_than_the_sound_for_leaving() {
        let mut room = Room::new();
        // Nobody waits for another one.
        assert!(room.hears(Question).await);
        room.sounds.finish().await;
        assert!(room.hears(Leave).await);
        room.stage.ends.add_permits(1);
        room.sounds.finish().await;
        assert!(room.sounds.last.is_none());
    }

    #[test]
    fn if_a_file_is_gone_or_no_sound_domas_own_plays() {
        let folder = tempfile::tempdir().unwrap();
        doma_tunes::write(folder.path()).unwrap();
        std::fs::write(folder.path().join("broken.wav"), "no sound").unwrap();
        let sound = |event: SoundEvent, own: &str| Sound {
            event,
            own: Some(folder.path().join(own)),
            domas: folder.path().join(format!("{}.wav", event.name())),
            percent: 100,
        };
        // There is one for each event, and Doma can read it.
        for event in SoundEvent::ALL {
            let domas = read(&sound(event, "gone.wav")).unwrap();
            assert!(domas.length() < Duration::from_secs(4), "{event:?}");
            assert_eq!(read(&sound(event, "broken.wav")).unwrap(), domas);
        }
        let own = read(&sound(Trash, "start.wav")).unwrap();
        assert!(own.length() > Duration::from_secs(3));
        let leave = read(&sound(Leave, "gone.wav")).unwrap();
        assert!(leave.length() < LEAVES_WITHIN);
    }
}
