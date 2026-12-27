//! The review of a layout: which mistakes it finds, and what it leaves alone. Every rule has a window with the mistake and one
//! that looks nearly the same without it.

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "page",
    name: "Page",
};

/// A window that shows the same all the time.
struct Page {
    size: (f32, f32),
    least: (f32, f32),
    show: Box<dyn Fn(&ViewCx) -> View>,
}

impl App for Page {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        let spec = WindowSpec::new("page", "Page", self.size.0, self.size.1);
        vec![spec.min_size(self.least.0, self.least.1)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        (self.show)(cx)
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}
}

fn page_with(
    size: (f32, f32),
    least: (f32, f32),
    show: impl Fn(&ViewCx) -> View + 'static,
) -> Harness<Page> {
    let show = std::cell::Cell::new(Some(Box::new(show) as Box<dyn Fn(&ViewCx) -> View>));
    Harness::unreviewed(APP, move |_, _| Page {
        size,
        least,
        show: show.take().expect("the page is opened once"),
    })
}

/// The mistakes in a window of 200 by 100, and the control of each.
fn flaws(show: impl Fn(&ViewCx) -> View + 'static) -> Vec<(Flaw, String)> {
    let found = page_with((200.0, 100.0), (200.0, 100.0), show).review();
    found
        .into_iter()
        .map(|finding| (finding.flaw, finding.id))
        .collect()
}

fn one(flaw: Flaw, id: &str) -> Vec<(Flaw, String)> {
    vec![(flaw, id.to_string())]
}

const LONG: &str = "Somebody wrote far more here than there is room for";

#[test]
fn words_end_at_an_edge_only_if_something_says_that_there_is_more() {
    let cut = |view: View| flaws(move |_| column([view.clone()]).align(Align::Start));
    // An ellipsis does. So does another line.
    assert_eq!(cut(label("page.words", LONG).width(100.0)), []);
    assert_eq!(cut(paragraph(LONG).id("page.words").width(100.0)), []);
    let rigid = label("page.words", LONG).rigid().min_width(400.0);
    assert_eq!(cut(row([rigid.clone()])), one(Flaw::Cut, "page.words"));
    // Whoever scrolls gets to the rest.
    let mut across = scroll("page.scroll", rigid.clone())
        .width(200.0)
        .height(60.0);
    across.scroll = across.scroll.map(|scroll| Scroll {
        across: true,
        ..scroll
    });
    assert_eq!(cut(across), []);
    // Down is no help for what is too wide.
    let down = scroll("page.scroll", rigid).width(200.0).height(60.0);
    assert_eq!(cut(down), one(Flaw::Cut, "page.words"));
}

/// A paragraph gives way in a row, but a scroll view must not squeeze it.
#[test]
fn a_paragraph_scrolls() {
    let show = |_: &ViewCx| {
        // With padding of its own, its lines are shorter than it is wide.
        let words = paragraph([LONG; 8].join(" "))
            .id("page.words")
            .padding(20.0);
        column([scroll("page.scroll", words).grow()])
    };
    assert_eq!(flaws(show), []);
    let mut app = page_with((200.0, 100.0), (200.0, 100.0), show);
    app.scroll("page.scroll", 5000.0);
    let end = app.node("page.words").bounds;
    assert_eq!((end.y + end.height, end.height), (100.0, 100.0));
}

#[test]
fn what_people_click_on_says_its_whole_name() {
    let link = |width: f32| {
        move |_: &ViewCx| column([link("page.link", "Same as the others").width(width)])
    };
    assert_eq!(flaws(link(150.0)), []);
    assert_eq!(flaws(link(50.0)), one(Flaw::Shortened, "page.link"));
    // A tooltip has the rest.
    let told = move |cx: &ViewCx| link(50.0)(cx).tooltip("Same as the others");
    assert_eq!(flaws(told), []);
    // Of a file's name, a part is enough, but not one letter.
    let name = |width: f32| {
        move |_: &ViewCx| column([label("page.name", "harbor-at-night.jpg").width(width)])
    };
    assert_eq!(flaws(name(60.0)), []);
    assert_eq!(flaws(name(18.0)), one(Flaw::Shortened, "page.name"));
}

#[test]
fn neighbors_have_places_of_their_own() {
    let two = |high: f32| {
        move |_: &ViewCx| {
            let words = column([label("page.first", "First"), label("page.second", "Second")]);
            column([words.height(high).rigid(), button("page.use", "Use")]).align(Align::Start)
        }
    };
    assert_eq!(flaws(two(34.0)), []);
    assert_eq!(flaws(two(20.0)), one(Flaw::Covered, "page.second"));
    // What has a place of its own is meant to lie above the others, and so is what lies in a stack.
    let above = |_: &ViewCx| {
        let balloon = column([label("page.balloon", "Caps Lock is on")]).surface(Part::Tip);
        column([label("page.first", "First"), balloon.at(0.0, 4.0)])
    };
    assert_eq!(flaws(above), []);
    let pile = |_: &ViewCx| stack([label("page.first", "First"), label("page.second", "Second")]);
    assert_eq!(flaws(pile), []);
}

#[test]
fn two_words_have_a_gap_between_them() {
    let row = |gap: f32| {
        move |_: &ViewCx| row([label("page.warm", "Warmer"), label("page.when", "When")]).gap(gap)
    };
    assert_eq!(flaws(row(6.0)), []);
    assert_eq!(flaws(row(0.0)), one(Flaw::Crowded, "page.warm"));
}

#[test]
fn everything_can_be_reached() {
    let far = |gap: f32| {
        move |_: &ViewCx| {
            row([crate::gap(gap), button("page.use", "Use").rigid()]).align(Align::Start)
        }
    };
    assert_eq!(flaws(far(80.0)), []);
    assert_eq!(flaws(far(130.0)), one(Flaw::Outside, "page.use"));
    let all = page_with((200.0, 100.0), (200.0, 100.0), far(130.0)).review();
    assert_eq!(all[0].what, "reaches 5 px too far at the right");
    let scrolls = move |cx: &ViewCx| {
        let mut across = scroll("page.scroll", far(130.0)(cx)).grow();
        across.scroll = across.scroll.map(|scroll| Scroll {
            across: true,
            ..scroll
        });
        across
    };
    assert_eq!(flaws(scrolls), []);
}

#[test]
fn the_words_of_a_row_stand_on_one_line() {
    let row_with = |down: f32| {
        move |_: &ViewCx| {
            let second = label("page.second", "Second").margins(down, 0.0, 0.0, 0.0);
            row([
                label("page.first", "First"),
                second,
                label("page.third", "Third"),
            ])
            .align(Align::Start)
            .gap(8.0)
        }
    };
    assert_eq!(flaws(row_with(0.0)), []);
    assert_eq!(flaws(row_with(1.0)), one(Flaw::Crooked, "page.second"));
    // So far down, it is meant to be there.
    assert_eq!(flaws(row_with(12.0)), []);
    // Larger letters stand lower.
    let title = |_: &ViewCx| {
        row([
            label("page.title", "Title").text(Type::Title),
            text("beside it"),
        ])
        .gap(8.0)
    };
    assert_eq!(flaws(title), []);
}

/// A label, a field and a button are of different heights, and half a pixel is rounded differently at every scale.
#[test]
fn all_controls_beside_each_other_stand_on_one_line_at_every_scale() {
    let all = |_: &ViewCx| {
        row([
            label("page.label", "Name"),
            text_field("page.field", "harbor").width(80.0),
            button("page.button", "Browse"),
            drop_down("page.drop", Some(0), ["For all my computers"]).width(160.0),
            check_box("page.check", "Keep", true),
        ])
        .gap(8.0)
    };
    let found = page_with((600.0, 41.0), (600.0, 41.0), all).review();
    assert_eq!(found, []);
}

#[test]
fn edges_below_each_other_meet_or_are_far_apart() {
    let boxes = |inset: f32| {
        move |_: &ViewCx| {
            let sunk = |id: &str| column([]).id(id).surface(Part::Sunk).height(30.0);
            column([
                sunk("page.above"),
                sunk("page.below").margins(0.0, inset, 0.0, 0.0),
            ])
            .gap(6.0)
        }
    };
    assert_eq!(flaws(boxes(0.0)), []);
    assert_eq!(flaws(boxes(20.0)), []);
    // The lines around a box can make a difference of one pixel, and the design has that, too.
    assert_eq!(flaws(boxes(1.0)), []);
    assert_eq!(flaws(boxes(2.0)), one(Flaw::Ragged, "page.below"));
}

/// A log has lines of any length, and nobody chose how wide they are.
#[test]
fn a_long_text_scrolls_as_far_as_its_longest_line() {
    for letters in 28..40 {
        let line = "x".repeat(letters);
        let log =
            move |_: &ViewCx| column([long_text("page.log", line.as_str()).name("Log").grow()]);
        assert_eq!(flaws(log), [], "{letters} letters");
    }
}

#[test]
fn a_page_is_looked_at_down_to_its_end() {
    let page = |gap: f32| {
        move |_: &ViewCx| {
            let rows = (0..20).map(|at| label(format!("page.row.{at}"), "Harbor").rigid());
            let end = row([label("page.first", "Warmer"), label("page.second", "When")]);
            let all = column(rows.chain([end.gap(gap).rigid()]));
            column([scroll("page.scroll", all).bar_when_needed()])
        }
    };
    assert_eq!(flaws(page(8.0)), []);
    assert_eq!(flaws(page(0.0)), one(Flaw::Crowded, "page.first"));
}

#[test]
fn words_stay_in_the_box_around_them() {
    let boxed = |width: f32, height: f32, words: &'static str| {
        move |_: &ViewCx| {
            let words = text(words).id("page.words").rigid();
            let around = row([words]).surface(Part::Sunk).padding(3.0);
            column([around.size(width, height).rigid()]).align(Align::Start)
        }
    };
    assert_eq!(flaws(boxed(100.0, 24.0, "Harbor")), []);
    assert_eq!(
        flaws(boxed(100.0, 24.0, "Harbor at night in winter")),
        one(Flaw::Outside, "page.words")
    );
    let lines = |high: f32| {
        move |_: &ViewCx| {
            let lines = ["one", "two"].map(|id| text("Harbor").id(id).rigid());
            let around = column(lines).surface(Part::Sunk).height(high);
            column([around.rigid()])
        }
    };
    assert_eq!(flaws(lines(36.0)), []);
    assert_eq!(flaws(lines(20.0)), one(Flaw::Outside, "two"));
}

/// A few pixels bring up no bar, but nothing is lost.
#[test]
fn the_end_of_a_list_can_be_reached_at_every_scale() {
    for (scale, room) in [(1.0, 107.0), (1.25, 108.0), (1.5, 106.0), (2.0, 107.0)] {
        let mut app = page_with((200.0, 200.0), (200.0, 200.0), move |_: &ViewCx| {
            let rows = (0..6).map(|at| {
                let row = column([]).id(format!("page.row.{at}")).height(18.0);
                row.role(Kit::Pane).name(format!("Row {at}")).rigid()
            });
            let list = scroll("page.scroll", column(rows)).bar_when_needed();
            column([list.height(room).rigid().share(0.0)])
        });
        app.set_scale(scale);
        app.scroll("page.scroll", 100.0);
        let bounds = |id: &str| app.node(id).bounds;
        let (last, list) = (bounds("page.row.5"), bounds("page.scroll"));
        assert!(last.height >= 18.0, "{scale}: {last:?} in {list:?}");
    }
}

/// Each of ten rows is rounded up at 125%, and the room for all of them only once.
#[test]
fn what_fits_at_100_percent_fits_at_every_scale() {
    let rows = |count: usize| {
        move |_: &ViewCx| {
            let rows = (0..count).map(|_| column([]).height(18.0).rigid());
            let list = scroll("page.scroll", column(rows)).bar_when_needed();
            column([list.height(18.0 * count as f32).rigid().share(0.0)])
        }
    };
    assert_eq!(flaws(rows(5)), []);
    let page = |count: usize| page_with((200.0, 400.0), (200.0, 400.0), rows(count)).review();
    assert_eq!(page(10), []);
    let many = page(14);
    assert_eq!((many.len(), many[0].flaw), (1, Flaw::Scrolls));
    assert_eq!(
        many[0].at.iter().map(|at| at.scale).collect::<Vec<_>>(),
        [1.25]
    );
}

#[test]
fn a_list_scrolls_only_to_where_there_is_something() {
    let across = |wide: f32| {
        move |_: &ViewCx| {
            let row = column([]).surface(Part::Sunk).size(wide, 10.0).rigid();
            column([scroll_both("page.scroll", row)])
        }
    };
    assert_eq!(flaws(across(150.0)), []);
    assert_eq!(flaws(across(300.0)), []);
    // The bar takes 16 of the 200.
    assert_eq!(flaws(across(189.0)), one(Flaw::Scrolls, "page.scroll"));
    // The name ends in an ellipsis, and what it stands for is no reason to scroll.
    let name = |clips: bool| {
        move |_: &ViewCx| {
            let cell = row([text(LONG).width(60.0)]).when(clips, View::clip);
            column([scroll_both("page.scroll", cell)])
        }
    };
    assert_eq!(flaws(name(true)), []);
    assert_eq!(flaws(name(false)), one(Flaw::Scrolls, "page.scroll"));
}

/// The names of items have places of their own, and no layout keeps them apart.
#[test]
fn the_names_of_items_stay_in_their_places() {
    let names = |first: &'static str| {
        move |cx: &ViewCx| {
            let show = move |at: usize| {
                let name = text([first, "Notes"][at]).rigid().min_width(0.0);
                column([row([name]).width(80.0)]).id(format!("page.item.{at}"))
            };
            column([Icons::new("page.icons", 2).show(cx, show)])
        }
    };
    assert_eq!(flaws(names("Music")), []);
    let long = page_with(
        (300.0, 100.0),
        (300.0, 100.0),
        names("Screenshot_harbor_at_night.png"),
    )
    .review();
    let kinds: Vec<Flaw> = long.iter().map(|finding| finding.flaw).collect();
    assert!(
        kinds.contains(&Flaw::Covered) || kinds.contains(&Flaw::Outside),
        "{long:?}"
    );
}

#[test]
fn a_window_is_also_looked_at_as_small_as_it_gets() {
    let bar = |_: &ViewCx| {
        row([
            label("page.words", "Lets you in with your key"),
            spacer(),
            button("page.use", "Use"),
        ])
    };
    assert_eq!(page_with((400.0, 41.0), (400.0, 41.0), bar).review(), []);
    let mut small = page_with((400.0, 41.0), (60.0, 41.0), bar);
    let found = small.review();
    assert_eq!(found[0].at[0].size, (60.0, 41.0));
}

#[test]
fn what_is_on_purpose_is_none() {
    let shows = |meant: bool| {
        move |_: &ViewCx| {
            row([label("page.warm", "Warmer"), label("page.when", "When")])
                .when(meant, |row| row.on_purpose(Flaw::Crowded))
        }
    };
    assert_eq!(flaws(shows(false)).len(), 1);
    assert_eq!(flaws(shows(true)), []);
    // Only that is, and nothing else.
    let other = move |cx: &ViewCx| shows(false)(cx).on_purpose(Flaw::Cut);
    assert_eq!(flaws(other).len(), 1);
}

/// A window that the app makes larger, with a view that stays the same.
struct Growing(f32);

impl App for Growing {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("page", "Page", 200.0, self.0).min_size(200.0, 100.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        column([
            button("page.grow", "Grow"),
            column([])
                .id("page.rest")
                .role(Kit::Pane)
                .name("Rest")
                .grow(),
        ])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        if event.what == What::Activate {
            self.0 = 160.0;
        }
    }
}

#[test]
fn a_window_that_the_app_resizes_is_laid_out_again() {
    let mut app = Harness::new(APP, |_, _| Growing(120.0));
    let before = app.node("page.rest").bounds.height;
    app.click("page.grow");
    assert_eq!(app.size_of("page"), (200.0, 160.0));
    assert_eq!(app.node("page.rest").bounds.height, before + 40.0);
}

/// It lays every window out a few more times. The app and its windows must not notice.
#[test]
fn nobody_notices_the_review() {
    let show = |cx: &ViewCx| {
        let rows = (0..40).map(|at| label(format!("page.row.{at}"), format!("Row {at}")));
        column([
            text_field("page.field", "").width(120.0),
            scroll("page.scroll", column(rows)).grow(),
            label("page.trial", if cx.is_trial() { "Trial" } else { "Real" }),
        ])
    };
    let mut app = page_with((200.0, 100.0), (120.0, 80.0), show);
    app.click("page.field");
    app.type_text("half typed");
    app.scroll("page.scroll", 30.0);
    let (tree, saved, counts) = (app.tree(), app.saved(), app.counts());
    let picture = app.picture();
    app.review();
    assert_eq!((app.tree(), app.saved()), (tree, saved));
    assert_eq!(app.counts(), counts);
    assert!(app.picture() == picture);
    assert_eq!(app.node("page.trial").name, "Real");
}

#[test]
#[should_panic(expected = "page.warm, “Warmer”, and “When” stand together like one word")]
fn a_test_fails_as_soon_as_something_looks_wrong() {
    let _ = Harness::new(APP, |_, _| Page {
        size: (200.0, 100.0),
        least: (200.0, 100.0),
        show: Box::new(|_| row([label("page.warm", "Warmer"), label("page.when", "When")])),
    });
}
