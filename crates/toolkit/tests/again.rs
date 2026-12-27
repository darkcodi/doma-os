//! What moves by itself: it is asked once before each picture, and only as long as it wants to.

use doma_toolkit::*;
use std::time::Duration;

/// A ball that rolls to the right, a pixel in each millisecond, up to the end of its way.
#[derive(Debug, PartialEq)]
struct Ball {
    rolls: bool,
}

#[derive(Default)]
struct Way(i32);

const END: i32 = 100;

impl Control for Ball {
    fn draw(&self, cx: &mut DrawCx) {
        let (place, at) = (cx.rect(), cx.state::<Way>().0);
        cx.fill(
            Rect::new(place.x + at, place.y, 10, 10),
            Color::new(200, 0, 0, 255),
        );
        if self.rolls && at < END {
            cx.again();
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let Input::Again(passed) = input else {
            return false;
        };
        let way: &mut Way = cx.state();
        way.0 = (way.0 + passed.as_millis() as i32).min(END);
        if way.0 == END {
            cx.tell(What::Activate);
        }
        true
    }
}

#[derive(Default)]
struct Alley {
    rolls: bool,
    arrived: u32,
}

impl App for Alley {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("alley", "Alley", 300.0, 120.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let ball = View::of("ball", Kit::Canvas, Ball { rolls: self.rolls });
        column([
            ball.name("Ball").size(200.0, 10.0),
            button("roll", "Roll"),
            label("arrived", self.arrived.to_string()),
        ])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match (event.id.as_str(), event.what) {
            ("roll", What::Activate) => self.rolls = true,
            ("ball", What::Activate) => self.arrived += 1,
            _ => {}
        }
    }

    fn message(&mut self, (): (), _: &mut Cx<()>) {}
}

const APP: AppInfo = AppInfo {
    id: "alley",
    name: "Alley",
};

#[test]
fn it_moves_with_each_picture_until_it_is_there() {
    let mut app = Harness::unreviewed(APP, |_, _| Alley::default());
    app.pass(Duration::from_secs(3));
    let rest = app.counts();
    app.pass(Duration::from_secs(3));
    assert_eq!(app.counts(), rest, "nothing moves yet");
    app.click("roll");
    let (views, frames) = (app.counts().views, app.counts().frames);
    for _ in 0..6 {
        app.pass(Duration::from_millis(16));
    }
    // One for each, and here also one when it looks whether a picture has failed to come.
    let drawn = app.counts().frames - frames;
    assert!((6..=8).contains(&drawn), "{drawn}");
    assert_eq!(
        app.counts().views,
        views,
        "the app isn't asked for each picture"
    );
    assert_eq!(app.node("arrived").name, "0");
    app.pass(Duration::from_millis(16));
    assert_eq!(app.node("arrived").name, "1");
    app.pass(Duration::from_secs(3));
    let end = app.counts();
    app.pass(Duration::from_secs(3));
    assert_eq!(app.counts(), end, "it is there, and nothing goes on");
    assert_eq!(app.node("arrived").name, "1");
}
