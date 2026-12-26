//! The names a program uses for what is in `look.toml`. A typo is found by the compiler, and a name the file
//! doesn't have by the check when it is read.

macro_rules! names {
    ($(#[$doc:meta])* $name:ident { $($(#[$about:meta])* $variant:ident = $text:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
        #[repr(u8)]
        pub enum $name { $($(#[$about])* $variant),* }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            /// The name in `look.toml`.
            pub const fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),* }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                match name { $($text => Some(Self::$variant),)* _ => None }
            }
        }
    };
}

names! {
    /// A color of the table `[color]`. Small enough to be the brush of a text layout.
    #[derive(Default)]
    Paint {
        Face = "face",
        FaceUp = "face-up",
        FaceDown = "face-down",
        Light = "light",
        Shade = "shade",
        ShadeDeep = "shade-deep",
        Edge = "edge",
        EdgeIdle = "edge-idle",
        Doc = "doc",
        RowLine = "row-line",
        Arrow = "arrow",
        Desk = "desk",
        Fade = "fade",
        Night = "night",
        #[default]
        Ink = "ink",
        InkSoft = "ink-soft",
        InkOff = "ink-off",
        InkHint = "ink-hint",
        InkStrip = "ink-strip",
        InkStatus = "ink-status",
        InkIdle = "ink-idle",
        InkDesk = "ink-desk",
        Tab = "tab",
        TabLight = "tab-light",
        TabShade = "tab-shade",
        TabEdge = "tab-edge",
        TabIdle = "tab-idle",
        Select = "select",
        SelectInk = "select-ink",
        SelectInkSoft = "select-ink-soft",
        SelectSoft = "select-soft",
        SearchInkSoft = "search-ink-soft",
        Mark = "mark",
        Yes = "yes",
        Warn = "warn",
        No = "no",
        Preview = "preview",
        PreviewLight = "preview-light",
        Kept = "kept",
        KeptWith = "kept-with",
        HatchGround = "hatch-ground",
        HatchLine = "hatch-line",
        HatchStrong = "hatch-strong",
        StorageApps = "storage-apps",
        TermGround = "term-ground",
        TermInk = "term-ink",
        TermGreen = "term-green",
        TermBlue = "term-blue",
        TermYellow = "term-yellow",
    }
}

names! {
    /// A style of text, from the table `[text]`.
    #[derive(Default)]
    Type {
        #[default]
        Body = "body",
        Strong = "strong",
        Number = "number",
        Small = "small",
        SmallStrong = "small-strong",
        Tab = "tab",
        Header = "header",
        Key = "key",
        Badge = "badge",
        Desk = "desk",
        DeskbarMenu = "deskbar-menu",
        Clock = "clock",
        Lead = "lead",
        Title = "title",
        Welcome = "welcome",
        About = "about",
        Search = "search",
        SearchMark = "search-mark",
        Sum = "sum",
        ScreenNumber = "screen-number",
        ScreenName = "screen-name",
        CoverClock = "cover-clock",
        CoverDate = "cover-date",
        Editor = "editor",
        EditorStrong = "editor-strong",
        Mono = "mono",
        Diff = "diff",
        DiffStrong = "diff-strong",
    }
}

names! {
    /// A part of the interface that has a [`Surface`](crate::Surface), from the table `[surface]`.
    Part {
        Frame = "frame",
        FrameFront = "frame-front",
        Well = "well",
        WellFront = "well-front",
        FramePreview = "frame-preview",
        WellPreview = "well-preview",
        Tab = "tab",
        TabFront = "tab-front",
        TabBehind = "tab-behind",
        TabBehindFront = "tab-behind-front",
        TabTarget = "tab-target",
        TabTemporary = "tab-temporary",
        TabBox = "tab-box",
        TabBoxFront = "tab-box-front",
        MenuBar = "menu-bar",
        MenuTitle = "menu-title",
        Menu = "menu",
        MenuItem = "menu-item",
        Key = "key",
        Button = "button",
        ButtonDefault = "button-default",
        DropDown = "drop-down",
        Field = "field",
        Check = "check",
        Radio = "radio",
        Focus = "focus",
        Slider = "slider",
        SliderKnob = "slider-knob",
        Progress = "progress",
        ProgressBar = "progress-bar",
        Group = "group",
        Sunk = "sunk",
        Separator = "separator",
        ScrollBar = "scroll-bar",
        ScrollTrack = "scroll-track",
        ScrollUp = "scroll-up",
        ScrollDown = "scroll-down",
        ScrollThumb = "scroll-thumb",
        Header = "header",
        HeaderCell = "header-cell",
        Row = "row",
        RowTall = "row-tall",
        StatusBar = "status-bar",
        IconLabel = "icon-label",
        IconLabelTemporary = "icon-label-temporary",
        DeskLabel = "desk-label",
        Kept = "kept",
        Temporary = "temporary",
        Ledge = "ledge",
        LedgeLabel = "ledge-label",
        PegKept = "peg-kept",
        PegKeptWith = "peg-kept-with",
        PegTemporary = "peg-temporary",
        Visiting = "visiting",
        VisitingLabel = "visiting-label",
        Deskbar = "deskbar",
        DeskbarMenu = "deskbar-menu",
        DeskbarTray = "deskbar-tray",
        DeskbarGlyph = "deskbar-glyph",
        DeskbarChanges = "deskbar-changes",
        Badge = "badge",
        Workspace = "workspace",
        WorkspaceWindow = "workspace-window",
        DeskbarApps = "deskbar-apps",
        DeskbarApp = "deskbar-app",
        Search = "search",
        SearchField = "search-field",
        SearchRow = "search-row",
        AlertStrip = "alert-strip",
        Section = "section",
        Version = "version",
        VersionPushed = "version-pushed",
        VersionHere = "version-here",
        VersionLine = "version-line",
        Diff = "diff",
        DiffFile = "diff-file",
        DiffAdded = "diff-added",
        DiffRemoved = "diff-removed",
        Picture = "picture",
        Wallpaper = "wallpaper",
        DeskPlan = "desk-plan",
        Screen = "screen",
        Warning = "warning",
        Viewer = "viewer",
        ViewerPicture = "viewer-picture",
        Terminal = "terminal",
        StorageCleared = "storage-cleared",
        StorageTemporary = "storage-temporary",
    }
}

names! {
    /// What is going on with a part.
    #[derive(Default)]
    State {
        #[default]
        Rest = "rest",
        Hover = "hover",
        Pressed = "pressed",
        /// Also open, on, under the keyboard in a menu, or in front.
        Selected = "selected",
        Disabled = "disabled",
        Focus = "focus",
    }
}
