//! The complete allowlist for the choices made inside Doma's apps.
//! Keep these tables sparse. The app has the defaults, including the ones
//! that depend on the folder, the document or the installed fonts.

use super::{
    Activation, Entry, Field, Format, Kind, Scope, Storage, choice, entry, integer, may_have,
    needs, one_of, ordered_list, table, text,
};
use Kind::Switch;

fn map(of: Kind) -> Kind {
    Kind::Map {
        keys: Format::Line,
        of: Box::new(of),
    }
}

fn array(length: usize, of: Kind) -> Kind {
    Kind::Array {
        length,
        of: Box::new(of),
    }
}

fn sizes(of: &[i64]) -> Kind {
    Kind::IntegerChoice { of: of.to_vec() }
}

/// What the toolkit remembers for one set of columns.
pub(super) fn columns() -> Kind {
    table(vec![
        may_have(
            "widths",
            map(Kind::Number {
                min: 0.0,
                max: 65535.0,
            }),
        ),
        may_have("sort", text(Format::Line)),
        may_have("backwards", Switch),
    ])
}

fn preferences(app: &str, fields: Vec<Field>) -> Entry {
    entry(
        &format!("preferences.{app}"),
        Scope::Private,
        Storage::Profile,
        Activation::Live,
        table(fields),
    )
}

pub(super) fn entries() -> Vec<Entry> {
    vec![
        preferences("calculator", vec![may_have("digit-grouping", Switch)]),
        preferences(
            "devices",
            vec![may_have("by", choice(&["Sort", "Connection"]))],
        ),
        preferences(
            "settings",
            vec![
                may_have("shape", choice(&["large", "small", "list", "details"])),
                may_have("show-each-battery", Switch),
            ],
        ),
        preferences(
            "printers",
            vec![
                may_have("shape", choice(&["large", "details"])),
                may_have("status-bars", map(Switch)),
                may_have("default", text(Format::Line)),
                may_have(
                    "queues",
                    map(table(vec![
                        needs("address", text(Format::Line)),
                        needs("name", text(Format::Line)),
                        may_have("place", text(Format::Line)),
                        may_have("model", text(Format::Line)),
                    ])),
                ),
            ],
        ),
        preferences("updates", vec![may_have("details", Switch)]),
        preferences(
            "software",
            vec![
                may_have("only-installed", Switch),
                may_have("extrepo", Switch),
                may_have("extra", ordered_list(text(Format::Line))),
            ],
        )
        .sensitive(),
        preferences(
            "terminal",
            vec![
                may_have("ground", choice(&["white", "black"])),
                may_have("size", sizes(&[10, 12, 13, 15, 17, 18, 20, 22, 25, 30, 40])),
                may_have("cursor", choice(&["block", "bar", "line"])),
                may_have("blinks", Switch),
                may_have("kept", sizes(&[1000, 5000, 20000, 50000])),
                may_have("marks", Switch),
                may_have("checks-paste", Switch),
            ],
        ),
        preferences(
            "notepad",
            vec![
                may_have("wrap", Switch),
                may_have("even", Switch),
                may_have(
                    "size",
                    sizes(&[9, 10, 11, 12, 13, 14, 16, 18, 21, 24, 32, 48]),
                ),
                may_have("status", Switch),
            ],
        ),
        preferences(
            "services",
            vec![may_have("system", Switch), may_have("columns", columns())],
        ),
        preferences(
            "tasks",
            vec![
                may_have(
                    "tab",
                    choice(&[
                        "applications",
                        "processes",
                        "performance",
                        "startup",
                        "problems",
                    ]),
                ),
                may_have("speed", choice(&["high", "normal", "low", "paused"])),
                may_have("system", Switch),
                may_have("more", ordered_list(choice(&["threads", "user"]))),
                may_have("applications", columns()),
                may_have("processes", columns()),
                may_have("problems", columns()),
                may_have("startups", columns()),
                may_have(
                    "off",
                    ordered_list(one_of(
                        Vec::new(),
                        vec![
                            may_have("open", text(Format::App)),
                            may_have("run", text(Format::Command)),
                        ],
                    )),
                ),
            ],
        ),
        preferences(
            "events",
            vec![
                may_have("log", choice(&["apps", "doma", "security", "system"])),
                may_have("everything", Switch),
                may_have("oldest-first", Switch),
                may_have("unfolded", Switch),
                may_have("columns", columns()),
            ],
        ),
        preferences(
            "minesweeper",
            vec![
                may_have(
                    "level",
                    choice(&["beginner", "intermediate", "expert", "custom"]),
                ),
                may_have(
                    "own",
                    table(vec![
                        needs("wide", integer(9, 30)),
                        needs("high", integer(9, 24)),
                        needs("mines", integer(10, 29 * 23)),
                    ]),
                ),
                may_have("questions", Switch),
            ],
        ),
        preferences(
            "solitaire",
            vec![
                may_have(
                    "back",
                    choice(&[
                        "weave",
                        "lattice",
                        "houses",
                        "canal",
                        "night",
                        "lake",
                        "lighthouse",
                        "window",
                    ]),
                ),
                may_have(
                    "rules",
                    table(vec![
                        may_have("draw", choice(&["one", "three"])),
                        may_have("scoring", choice(&["standard", "vegas", "none"])),
                        may_have("timed", Switch),
                    ]),
                ),
                may_have("status-bar", Switch),
            ],
        ),
        paint(),
        explorer(),
        preferences(
            "print",
            vec![may_have(
                "apps",
                Kind::Map {
                    keys: Format::App,
                    of: Box::new(table(vec![
                        may_have(
                            "paper",
                            choice(&["A3", "A4", "A5", "A6", "B5", "Letter", "Legal", "Tabloid"]),
                        ),
                        may_have("margins", choice(&["normal", "narrow", "wide", "none"])),
                        may_have("both-sides", Switch),
                        may_have("head", Switch),
                        may_have("foot", Switch),
                    ])),
                },
            )],
        ),
        preferences(
            "watcher",
            vec![
                may_have("lowers", Switch),
                may_have("left-alone", map(text(Format::Line))),
            ],
        ),
        preferences(
            "dialogs",
            vec![
                may_have("hidden", Switch),
                may_have(
                    "sort",
                    choice(&[
                        "after-restart",
                        "repository",
                        "size",
                        "type",
                        "changed",
                        "name",
                    ]),
                ),
                may_have("backwards", Switch),
                may_have("shape", choice(&["details", "list"])),
            ],
        ),
    ]
}

fn explorer() -> Entry {
    let habits = table(vec![
        may_have("tree", Switch),
        may_have(
            "size",
            array(
                2,
                Kind::Number {
                    min: 1.0,
                    max: 65535.0,
                },
            ),
        ),
        may_have("columns", columns()),
        may_have("columns-chosen", map(Switch)),
        may_have("extracts", Switch),
        may_have("disks-as-details", Switch),
        may_have("disk-columns", columns()),
    ]);
    let folder = table(vec![
        may_have(
            "view",
            choice(&[
                "thumbnails",
                "small-icons",
                "list",
                "details",
                "large-icons",
            ]),
        ),
        may_have("hidden", Switch),
        may_have(
            "sort",
            choice(&[
                "after-restart",
                "repository",
                "size",
                "type",
                "changed",
                "created",
                "items",
                "name",
            ]),
        ),
        may_have("backwards", Switch),
        may_have(
            "places",
            map(array(2, integer(i32::MIN.into(), i32::MAX.into()))),
        ),
    ]);
    preferences(
        "explorer",
        vec![may_have("habits", habits), may_have("folders", map(folder))],
    )
}

fn paint() -> Entry {
    let tool = || {
        choice(&[
            "free-select",
            "select",
            "eraser",
            "fill",
            "pick",
            "zoom",
            "pencil",
            "brush",
            "spray",
            "text",
            "line",
            "curve",
            "box",
            "polygon",
            "ellipse",
            "rounded",
        ])
    };
    let pixel = || array(4, integer(0, 255));
    preferences(
        "paint",
        vec![
            may_have("tool", tool()),
            may_have("colors", array(2, pixel())),
            may_have("palette", array(28, pixel())),
            may_have("line", integer(1, 100)),
            may_have("filling", choice(&["outline", "both", "solid"])),
            may_have("brush", array(2, integer(0, 3))),
            may_have("eraser", integer(1, 255)),
            may_have("spray", integer(1, 255)),
            may_have("covers", Switch),
            may_have("text-covers", Switch),
            may_have("letters", integer(8, 400)),
            may_have("bold", Switch),
            may_have("grid", Switch),
            may_have(
                "mark",
                table(vec![needs("tool", tool()), needs("color", pixel())]),
            ),
        ],
    )
}
