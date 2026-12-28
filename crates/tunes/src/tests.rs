use super::*;
use crate::measure::{Spectrum, Tone, alike, click, end, ends, loudness, off, picture};
use std::sync::LazyLock;

type Played = (Set, Event, Sound);

static ALL: LazyLock<Vec<Played>> = LazyLock::new(|| {
    let events = |set| Event::ALL.map(|event| (set, event, sound(set, event)));
    Set::ALL.into_iter().flat_map(events).collect()
});

fn get(set: Set, event: Event) -> &'static Sound {
    let found = ALL.iter().find(|all| (all.0, all.1) == (set, event));
    &found.unwrap().2
}

fn sine(hertz: f32, seconds: f32, strength: f32) -> Sound {
    let mut sound = Sound::silence(seconds);
    for side in &mut sound.sides {
        for (i, value) in side.iter_mut().enumerate() {
            *value = strength * (std::f32::consts::TAU * hertz * i as f32 / RATE as f32).sin();
        }
    }
    sound
}

#[test]
fn the_meters_are_right() {
    // EBU Tech 3341: a sine of 1000 Hz with -23 dB on both sides has -23 LUFS.
    let sound = sine(1000.0, 2.0, 10f32.powf(-23.0 / 20.0));
    assert!(
        (loudness(&sound) + 23.0).abs() < 0.1,
        "{}",
        loudness(&sound)
    );

    let Tone(hertz, _) = Spectrum::new(&sound, 0.0, 2.0).tones(0.5)[0];
    assert!((hertz - 1000.0).abs() < 0.1, "{hertz}");

    // A sound that stops in the middle clicks, and so does a step inside of it.
    let mut step = sine(1000.0, 0.5, 0.1);
    step.sides[0][12_345] += 0.05;
    let hard = sine(1010.3, 0.5, 0.1);
    for (sound, what) in [(step, "a step"), (hard, "a hard end")] {
        assert!(click(&sound) > -45.0, "{what}: {}", click(&sound));
    }
}

#[test]
fn every_sound_is_as_long_as_it_may_be() {
    for (set, event, sound) in &*ALL {
        let [least, most] = event.length();
        let seconds = sound.seconds();
        assert!(
            (least..=most).contains(&seconds),
            "{set:?} {event:?}: {seconds} s"
        );
        assert_eq!(sound.sides[0].len(), sound.sides[1].len());
    }
}

#[test]
fn all_sets_are_equally_loud_and_nobody_jumps() {
    for (set, event, sound) in &*ALL {
        let loud = loudness(sound);
        assert!(
            (loud - event.loudness()).abs() < 0.1,
            "{set:?} {event:?}: {loud} LUFS"
        );
        let peak = 20.0 * sound.peak().log10();
        assert!(peak < -6.0, "{set:?} {event:?}: a peak of {peak} dB");
    }
}

#[test]
fn nothing_clicks() {
    for (set, event, sound) in &*ALL {
        for side in &sound.sides {
            assert_eq!(
                [side[0], side[side.len() - 1]],
                [0.0, 0.0],
                "{set:?} {event:?}"
            );
        }
        assert!(
            click(sound) < -50.0,
            "{set:?} {event:?}: {} dB",
            click(sound)
        );
        assert!(
            end(sound) < -50.0,
            "{set:?} {event:?}: ends with {} dB",
            end(sound)
        );
    }
}

#[test]
fn a_laptop_can_play_it() {
    for (set, event, sound) in &*ALL {
        let low = Spectrum::new(sound, 0.0, sound.seconds()).below(200.0);
        assert!(low < 0.03, "{set:?} {event:?}: {low} is below 200 Hz");
        let lost = loudness(sound) - measure::loudness_on_a_laptop(sound);
        assert!(lost < 6.0, "{set:?} {event:?}: a laptop loses {lost} dB");
    }
}

#[test]
fn chords_are_in_tune() {
    for set in Set::ALL {
        for event in [Event::Start, Event::Leave, Event::Question] {
            let sound = get(set, event);
            for Tone(hertz, _) in Spectrum::new(sound, 0.0, sound.seconds()).tones(0.3) {
                let off = off(hertz);
                assert!(
                    off.abs() < 12.0,
                    "{set:?} {event:?}: {hertz} Hz is off by {off}"
                );
            }
        }
    }
}

#[test]
fn a_question_and_a_mistake_cannot_be_confused() {
    for set in Set::ALL {
        let (question, wrong) = (get(set, Event::Question), get(set, Event::Wrong));
        let [[a, b], [c, d]] = [ends(question), ends(wrong)];
        assert!(b > a * 1.2, "{set:?}: a question goes from {a} to {b}");
        assert!(d < c * 0.9, "{set:?}: a mistake goes from {c} to {d}");
        let rough = |sound: &Sound| Spectrum::new(sound, 0.0, sound.seconds()).rough();
        let [good, bad] = [question, wrong].map(rough);
        assert!(bad > good * 1.5, "{set:?}: {bad} rubs as little as {good}");
        let alike = alike(&picture(question), &picture(wrong));
        assert!(alike < 0.75, "{set:?}: {alike}");
    }
}

#[test]
fn a_file_says_what_is_in_it() {
    let sound = get(Set::Glass, Event::Locked);
    let file = wav::bytes(sound);
    let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
    assert_eq!(
        (&file[..4], &file[8..16], &file[36..40]),
        (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..])
    );
    assert_eq!((number(4) as usize, number(24)), (file.len() - 8, RATE));
    assert_eq!(number(40) as usize, sound.len() * 4);
    assert_eq!(file.len(), sound.len() * 4 + 44);
}

#[test]
fn no_two_events_of_a_set_sound_the_same() {
    for set in Set::ALL {
        let pictures = Event::ALL.map(|event| (event, picture(get(set, event))));
        for (i, (one, a)) in pictures.iter().enumerate() {
            for (two, b) in &pictures[i + 1..] {
                let alike = alike(a, b);
                assert!(
                    alike < 0.8,
                    "{set:?}: {one:?} and {two:?} are {alike:.2} alike"
                );
            }
        }
    }
}

/// The first strings kept their tone from the first moment to the last, and so they were an organ.
#[test]
fn strings_open_and_close() {
    let mut piece = synth::Piece::new(3.0);
    piece.strings(&["A4"], 0.0, [1.0, 0.8, 1.2], 0.1);
    let middle = |from, to| Spectrum::new(&piece.sound, from, to).middle();
    let [soft, full, gone] = [middle(0.1, 0.4), middle(1.1, 1.7), middle(2.6, 2.9)];
    assert!(full > soft * 1.2, "opens from {soft} to {full}");
    assert!(full > gone * 1.2, "closes from {full} to {gone}");
}

/// Six players who sway don't stay on one line of the spectrum, as a pipe does.
#[test]
fn strings_sway_once_they_have_settled() {
    let mut piece = synth::Piece::new(3.0);
    piece.strings(&["A4"], 0.0, [0.1, 2.8, 0.1], 0.1);
    // How much of what is around the third tone is more than 8 Hz away from it.
    let away = |from, to| {
        let part = Spectrum::new(&piece.sound, from, to);
        let between = |low, high| part.below(high) - part.below(low);
        1.0 - between(1312.0, 1328.0) / between(1270.0, 1370.0)
    };
    let [early, late] = [away(0.1, 0.6), away(1.6, 2.1)];
    assert!(late > early * 1.5, "{early} and then {late}");
}

/// The first Trash was full of small bells, and the owner expected paper.
#[test]
fn the_trash_is_paper_and_never_a_note() {
    let sounds = Paper::ALL.map(paper);
    for (which, sound) in Paper::ALL.iter().zip(&sounds) {
        // In noise no height is alone.
        let tones = Spectrum::new(sound, 0.0, sound.seconds()).tones(0.3);
        assert!(tones.len() > 20, "{which:?}: only {} tones", tones.len());
        assert!(click(sound) < -50.0, "{which:?}: {} dB", click(sound));
        assert!(end(sound) < -50.0, "{which:?}: ends with {}", end(sound));
        assert!((0.5..=1.0).contains(&sound.seconds()), "{which:?}");
        assert!(sound.peak() < 0.5, "{which:?}: {}", sound.peak());
    }
    for set in Set::ALL {
        assert_eq!(get(set, Event::Trash), &sounds[1], "{set:?}");
    }
    let [one, two, three] = sounds.each_ref().map(picture);
    for alike in [alike(&one, &two), alike(&one, &three), alike(&two, &three)] {
        assert!(alike < 0.8, "{alike}");
    }
}
