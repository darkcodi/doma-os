//! Clicks and keys through Sounds and Multimedia and Volume Control, with loudspeakers and microphones that exist only here.

use super::tests::Screen;
use crate::app::MAIN;
use crate::pages::devices::tests::system::Computer;
use crate::testing::Fake;
use doma_platform::sound::{FakeSound, Sound as _, SoundApp};
use doma_toolkit::MouseButton;
use std::sync::Arc;
use std::time::Duration;

const SOUNDS: &str = "doma:settings/sound";
const SOUND: &str = "doma:settings/sound/output";
const VOLUME: &str = "doma:settings/volume";
const PATIENCE: Duration = Duration::from_secs(20);

fn open(sound: FakeSound, address: &str) -> (Screen, Arc<FakeSound>) {
    let sound = Arc::new(sound);
    let computer = Computer {
        sound: sound.clone(),
        ..Computer::default()
    };
    (Screen::on(Fake::new(), address, computer), sound)
}

/// Apps that play, by their names.
fn apps<const N: usize>(names: [&str; N]) -> Vec<SoundApp> {
    let app = |name: &str| SoundApp {
        id: name.to_lowercase(),
        name: name.into(),
        icons: vec![name.to_lowercase()],
        title: None,
        percent: 100,
        muted: false,
    };
    names.map(app).into()
}

impl Screen {
    fn sound(&self, id: &str) -> String {
        self.value(&format!("settings.sound.{id}"))
    }

    fn focus(&mut self, id: &str) {
        let window = self.app.active_window().to_owned();
        self.app.invoke(&window, id, "focus", None).unwrap();
    }

    fn wait_for_value(&mut self, id: &str, value: &str) {
        self.app.wait_until(&format!("{id}: {value}"), |app| {
            app.has(id) && app.node(id).value.as_deref() == Some(value)
        });
    }
}

#[test]
fn the_tab_audio_is_the_approved_one() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    assert_eq!(screen.sound("output"), "Built-in loudspeakers");
    assert_eq!(screen.sound("volume"), "62%");
    assert_eq!(screen.sound("input"), "Built-in microphone");
    assert_eq!(screen.sound("input-volume"), "70%");
    screen.wait_for_value("settings.sound.level", "62%");
    screen.pictures("sound-audio");
    sound.speak(20);
    screen.wait_for_value("settings.sound.level", "20%");

    screen.choose("settings.sound.output", "settings.sound.output.2");
    assert_eq!(
        sound.state().borrow().output().unwrap().name,
        "Studio speaker"
    );
    assert_eq!(screen.sound("volume"), "40%");
    // With the keyboard, in the steps of the tray.
    screen.focus("settings.sound.volume");
    screen.press("Right");
    assert_eq!(screen.sound("volume"), "45%");
    screen.click("settings.sound.mute");
    assert!(sound.state().borrow().output().unwrap().muted);
    // Moving the slider is the way out of silence, but no way to turn on a microphone.
    screen.focus("settings.sound.volume");
    screen.press("Left");
    screen.click("settings.sound.input-mute");
    screen.focus("settings.sound.input-volume");
    screen.press("Home");
    let state = sound.state().borrow().clone();
    let (output, input) = (state.output().unwrap(), state.input().unwrap());
    assert_eq!((output.percent, output.muted), (40, false));
    assert_eq!((input.percent, input.muted), (0, true));

    screen.click("settings.sound.test");
    assert!(sound.script().calls().contains(&"test bluez-studio".into()));
    screen.click("settings.sound.control");
    assert_eq!(screen.opened(), ["settings doma:settings/volume"]);
}

#[test]
fn a_test_plays_once_at_a_time() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    let plays = sound.script().hold();
    screen.app.click("settings.sound.test");
    assert!(screen.app.node("settings.sound.test").disabled);
    plays.open();
    screen.app.wait_until("the end of the sound", |app| {
        !app.node("settings.sound.test").disabled
    });
    sound.script().deny();
    screen.click("settings.sound.test");
    let words = "Your account isn't allowed to do this.";
    assert_eq!(screen.name("settings.trouble"), words);
}

/// The one who listens stops on a thread of its own, a moment later, and nobody tells the app.
fn nobody_listens(screen: &mut Screen, sound: &FakeSound, when: &str) {
    screen.app.wait();
    let patient = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let quiet = patient.block_on(async { tokio::time::timeout(PATIENCE, sound.unheard()).await });
    assert!(quiet.is_ok(), "somebody listens: {when}");
}

#[test]
fn a_microphone_is_only_on_while_a_window_shows_it() {
    let (mut screen, sound) = open(FakeSound::pretend(), "");
    assert_eq!(sound.listeners(), 0);
    for page in ["sound", "volume"] {
        screen.app.call(&[&format!("doma:settings/{page}")]);
        screen.app.wait();
        if page == "sound" {
            // The first tab is about something else.
            assert_eq!(sound.listeners(), 0);
            screen.app.click("settings.sheet.2");
            screen.app.wait();
            assert_eq!(sound.listeners(), 0);
            screen.app.click("settings.sheet.1");
            screen.app.wait();
        }
        assert_eq!(sound.listeners(), 1, "{page}");
        if page == "sound" {
            screen.app.click("settings.sheet.0");
            nobody_listens(&mut screen, &sound, "on the tab Sounds");
            screen.app.click("settings.sheet.1");
            screen
                .app
                .wait_until("it listens again", |_| sound.listeners() == 1);
        }
        screen.app.close(page);
        nobody_listens(&mut screen, &sound, page);
    }
    assert_eq!(screen.app.active_window(), MAIN);
}

#[test]
fn a_microphone_is_off_while_nobody_sees_its_level() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    screen.wait_for_value("settings.sound.level", "62%");
    // Minimized, or behind the lock screen
    screen.app.show_window("sound", false);
    nobody_listens(&mut screen, &sound, "minimized");
    // What changes meanwhile doesn't turn it on.
    sound.pull("built-in-socket");
    screen.app.wait();
    assert_eq!(sound.listeners(), 0);
    screen.app.show_window("sound", true);
    screen.wait_for_value("settings.sound.level", "62%");
    // The other tab has no level.
    screen.app.call(&["doma:settings/sound/devices"]);
    nobody_listens(&mut screen, &sound, "on the tab Hardware");
    screen.app.restart();
    screen.app.wait();
    nobody_listens(&mut screen, &sound, "after a restart");
    screen.app.call(&["doma:settings/sound/input"]);
    screen.wait_for_value("settings.sound.level", "62%");
    assert_eq!(sound.listeners(), 1);
}

#[test]
fn a_slider_that_is_held_never_changes_another_device() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    screen.choose("settings.sound.output", "settings.sound.output.1");
    assert_eq!(screen.sound("volume"), "40%");
    screen.app.point_at("settings.sound.volume", 0.8, 0.5);
    screen.app.press_button(MouseButton::Left);
    screen.app.wait();
    let before = sound.script().calls().len();
    sound.pull("built-in-socket");
    screen.wait_for_value("settings.sound.output", "Built-in loudspeakers");
    let now = screen.sound("volume");
    screen.app.point_at("settings.sound.volume", 1.0, 0.5);
    screen.app.wait();
    assert_eq!(sound.script().calls().len(), before);
    assert_eq!(screen.sound("volume"), now);
    // Whoever takes it again means this one.
    screen.app.release_button(MouseButton::Left);
    screen.app.point_at("settings.sound.volume", 0.5, 0.5);
    screen.app.press_button(MouseButton::Left);
    screen.app.release_button(MouseButton::Left);
    screen.app.wait();
    assert_eq!(sound.script().calls().len(), before + 1);
}

#[test]
fn an_app_can_stop_and_start_while_its_slider_is_held() {
    let (mut screen, sound) = open(FakeSound::pretend(), VOLUME);
    let id = "settings.volume.app.firefox";
    screen.app.point_at(id, 0.5, 0.5);
    screen.app.press_button(MouseButton::Left);
    screen.app.wait();
    sound.play(apps(["Audacity"]));
    screen.app.wait_until("it has gone", |app| !app.has(id));
    let calls = sound.script().calls().len();
    screen
        .app
        .point_at("settings.volume.app.audacity", 0.5, 0.9);
    screen.app.wait();
    sound.play(apps(["Audacity", "Firefox"]));
    screen.app.wait_until("it is back", |app| app.has(id));
    screen.app.point_at(id, 0.5, 0.9);
    screen.app.wait();
    assert_eq!(sound.script().calls().len(), calls);
    assert_eq!(screen.value("settings.volume.app.audacity"), "100%");
    screen.app.release_button(MouseButton::Left);
    assert!(!screen.app.has("settings.trouble"));
}

#[test]
fn apps_can_call_themselves_what_they_want() {
    let (mut screen, sound) = open(FakeSound::pretend(), VOLUME);
    let mut all = apps(["Player", "x.mute", "Player ", "\u{5d0}\u{5d1} \u{1f3b5}"]);
    all[1].title = Some("W".repeat(200));
    all[1].percent = 130;
    sound.play(all);
    let odd = "settings.volume.app.x.mute";
    screen.wait_for_value(odd, "130%");
    screen.pictures("volume-odd");
    screen.focus(odd);
    screen.press("Down");
    screen.click(&format!("{odd}.mute"));
    let calls = sound.script().calls();
    let last = ["set-app-volume x.mute 95", "set-app-muted x.mute true"];
    assert_eq!(calls[calls.len() - 2..], last);
}

#[test]
fn a_headset_without_a_cable_is_only_heard_if_somebody_asks() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    screen.choose("settings.sound.input", "settings.sound.input.1");
    nobody_listens(&mut screen, &sound, "before trying the headset microphone");
    assert_eq!(sound.listeners(), 0);
    assert!(!screen.app.has("settings.sound.level"));
    screen.pictures("sound-headset");
    screen.click("settings.sound.try");
    screen.wait_for_value("settings.sound.level", "62%");
    assert_eq!(sound.listeners(), 1);
    // Another device changes nothing about that, and another choice ends it.
    screen.choose("settings.sound.output", "settings.sound.output.1");
    assert_eq!(sound.listeners(), 1);
    sound.pull("bluez-headset");
    screen.wait_for_value("settings.sound.input", "Built-in microphone");
    screen.wait_for_value("settings.sound.level", "62%");
}

#[test]
fn what_isnt_there_is_said_in_a_line() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    for id in ["built-in-voice", "bluez-headset"] {
        sound.pull(id);
    }
    screen
        .app
        .wait_until("no microphone", |app| app.has("settings.sound.no-input"));
    assert!(!screen.app.has("settings.sound.input"));
    screen.pictures("sound-no-microphone");
    for id in ["built-in", "built-in-socket", "bluez-studio"] {
        sound.pull(id);
    }
    screen
        .app
        .wait_until("no loudspeaker", |app| app.has("settings.sound.no-output"));
    sound.stop();
    screen
        .app
        .wait_until("no sound", |app| app.has("settings.sound.gone"));
    sound.start();
    screen
        .app
        .wait_until("sound again", |app| !app.has("settings.sound.gone"));

    let (mut screen, sound) = open(FakeSound::pretend(), VOLUME);
    for id in ["built-in-voice", "bluez-headset"] {
        sound.pull(id);
    }
    screen.app.wait_until("no microphone", |app| {
        !app.has("settings.volume.microphone")
    });
    screen.pictures("volume-no-microphone");
}

#[test]
fn the_tab_hardware_leads_to_device_manager() {
    let (mut screen, _) = open(FakeSound::pretend(), &format!("{SOUNDS}/devices"));
    let line = |at: usize| format!("settings.sound.devices.{at}");
    let names: Vec<_> = (0..3).map(|at| screen.name(&line(at))).collect();
    let chip = "Intel HD Audio, Realtek ALC293";
    assert_eq!(names, [chip, "Studio speaker", "Headset"]);
    screen.pictures("sound-hardware");
    screen.click(&line(1));
    screen.press("Down");
    assert!(screen.app.node(&line(2)).selected);
    screen.click("settings.sound.device-manager");
    assert_eq!(screen.opened(), ["devices "]);
}

#[test]
fn volume_control_has_a_column_for_each_app() {
    let (mut screen, sound) = open(FakeSound::pretend(), VOLUME);
    let app = |name: &str| format!("settings.volume.app.{name}");
    assert_eq!(screen.value("settings.volume.all"), "62%");
    assert_eq!(screen.value(&app("firefox")), "100%");
    assert_eq!(screen.name(&app("audacity")), "Audacity, Harbor.flac");
    screen.wait_for_value("settings.volume.level", "62%");
    screen.pictures("volume");
    screen.focus(&app("audacity"));
    screen.press("Down");
    assert_eq!(screen.value(&app("audacity")), "75%");
    screen.click(&app("firefox.mute"));
    screen.click("settings.volume.microphone.mute");
    let calls = sound.script().calls();
    let last = [
        "set-app-volume audacity 75",
        "set-app-muted firefox true",
        "set-muted built-in-voice true",
    ];
    assert_eq!(calls[calls.len() - 3..], last);

    // What stops is gone, also if somebody is just moving it.
    let held = sound.script().hold();
    screen.focus(&app("firefox"));
    screen.app.press("Down");
    sound.play(apps(["Audacity"]));
    held.open();
    screen
        .app
        .wait_until("one app", |window| !window.has(&app("firefox")));
    screen.app.wait();
    assert!(!screen.app.has("settings.trouble"));
    sound.play(Vec::new());
    screen
        .app
        .wait_until("nothing plays", |app| app.has("settings.volume.nothing"));
    screen.pictures("volume-nothing");
}

#[test]
fn many_apps_scroll_sideways() {
    let (mut screen, sound) = open(FakeSound::pretend(), VOLUME);
    let names = [
        "Firefox",
        "Audacity",
        "Vlc",
        "Elisa",
        "A long name of an app",
        "Mpv",
    ];
    let before = screen.app.size_of("volume").0;
    sound.play(apps(names));
    screen
        .app
        .wait_until("six apps", |app| app.has("settings.volume.app.mpv"));
    assert_eq!(screen.app.size_of("volume").0, before);
    screen.pictures("volume-many");
    screen.app.set_scale(1.0);
    screen.focus("settings.volume.app.mpv");
    let all = screen.app.node("settings.volume.apps").bounds;
    let last = screen.app.node("settings.volume.app.mpv").bounds;
    assert!(last.x >= all.x && last.x + last.width <= all.x + all.width);
}

#[test]
fn a_slider_is_faster_than_the_sound_server() {
    let (mut screen, sound) = open(FakeSound::pretend(), SOUND);
    let held = sound.script().hold();
    screen.focus("settings.sound.volume");
    for _ in 0..4 {
        screen.app.press("Right");
    }
    assert_eq!(screen.sound("volume"), "82%");
    held.open();
    screen.app.wait();
    assert_eq!(screen.sound("volume"), "82%");
    let calls = sound.script().calls();
    let last = ["set-volume built-in 67", "set-volume built-in 82"];
    assert_eq!(calls[calls.len() - 2..], last);
}

/// A WAV file with this many tenths of a second in it.
fn wave(tenths: usize) -> Vec<u8> {
    let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    file.extend(8000u32.to_le_bytes());
    file.extend(8000u32.to_le_bytes());
    file.extend([1, 0, 8, 0]);
    file.extend(b"data");
    file.extend((800 * tenths as u32).to_le_bytes());
    file.resize(file.len() + 800 * tenths, 128);
    file
}

#[test]
fn the_tab_sounds_is_the_approved_one() {
    let (mut screen, _) = open(FakeSound::pretend(), SOUNDS);
    screen.click("settings.sound.sounds.battery-low");
    assert_eq!(screen.sound("sounds.battery-low"), "Doma");
    assert_eq!(screen.sound("choice"), "Doma");
    screen.pictures("sound-sounds");
    // The arrow keys go through the list, and the sound below follows.
    screen.press("Down");
    assert!(screen.app.node("settings.sound.sounds.plugged").selected);
    screen.click("settings.sound.play");
    assert_eq!(screen.fake.sent("hear"), ["plugged doma"]);

    screen.choose("settings.sound.choice", "settings.sound.choice.0");
    assert!(screen.fake.file("doma.toml").contains("plugged = \"none\""));
    assert_eq!(screen.sound("sounds.plugged"), "None");
    assert!(screen.app.node("settings.sound.play").disabled);
    screen.choose("settings.sound.choice", "settings.sound.choice.1");
    assert_eq!(screen.sound("choice"), "Doma");

    screen.click("settings.sound.on");
    assert!(screen.fake.file("doma.toml").contains("on = false"));
    // Many steps of the slider are one change.
    screen.focus("settings.sound.loud");
    for _ in 0..3 {
        screen.app.press("Left");
    }
    let shown = screen.sound("loud");
    assert_ne!(shown, "100%");
    assert!(!screen.fake.file("doma.toml").contains("volume"));
    screen.app.pass(std::time::Duration::from_millis(500));
    screen.app.wait();
    let number = shown.trim_end_matches('%');
    let file = screen.fake.file("doma.toml");
    assert!(file.contains(&format!("volume = {number}")), "{file}");
    assert_eq!(screen.sound("loud"), shown);
}

#[test]
fn a_sound_of_ones_own_comes_into_the_profile_if_doma_can_play_it() {
    let (mut screen, _) = open(FakeSound::pretend(), SOUNDS);
    let music = screen.home().join("Music");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::write(music.join("Ding.wav"), wave(3)).unwrap();
    std::fs::write(music.join("Opera.wav"), wave(101)).unwrap();
    std::fs::write(music.join("Text.wav"), "no sound").unwrap();
    std::fs::write(music.join("cover.jpg"), "no sound").unwrap();
    let chooses = |screen: &mut Screen, name: &str| {
        screen.click("settings.sound.browse");
        let file = format!("settings.chooser.item.{name}");
        assert!(!screen.app.has("settings.chooser.item.cover.jpg"));
        screen.click(&file);
        screen.click("settings.chooser.choose");
    };
    screen.click("settings.sound.sounds.question");
    for (name, why) in [
        ("Opera.wav", "is longer than 10 seconds"),
        ("Text.wav", "isn't a WAV file that Doma can play"),
    ] {
        chooses(&mut screen, name);
        let said = format!("“{name}” {why}. Choose another one.");
        assert_eq!(screen.name("settings.trouble"), said);
    }
    assert_eq!(screen.sound("choice"), "Doma");
    chooses(&mut screen, "Ding.wav");
    assert_eq!(screen.sound("choice"), "Ding.wav");
    let file = screen.fake.file("doma.toml");
    assert!(file.contains("question = "), "{file}");
    screen.pictures("sound-own");
}
