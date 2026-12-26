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
        Light = "light",
        Shadow = "shadow",
        Dark = "dark",
        Doc = "doc",
        Desk = "desk",
        Fade = "fade",
        Night = "night",
        #[default]
        Ink = "ink",
        InkSoft = "ink-soft",
        InkOff = "ink-off",
        InkHint = "ink-hint",
        InkDesk = "ink-desk",
        Link = "link",
        Encrypted = "encrypted",
        Select = "select",
        SelectInk = "select-ink",
        SelectInkSoft = "select-ink-soft",
        SelectDots = "select-dots",
        SelectIdle = "select-idle",
        TitleFrom = "title-from",
        TitleTo = "title-to",
        TitleInk = "title-ink",
        TitleIdleFrom = "title-idle-from",
        TitleIdleTo = "title-idle-to",
        TitleIdleInk = "title-idle-ink",
        PreviewFrom = "preview-from",
        PreviewTo = "preview-to",
        Mark = "mark",
        Yes = "yes",
        Warn = "warn",
        No = "no",
        Tip = "tip",
        TipEdge = "tip-edge",
        PaneTop = "pane-top",
        Version = "version",
        VersionEdge = "version-edge",
        StorageApps = "storage-apps",
        StorageKept = "storage-kept",
        TermGround = "term-ground",
        TermInk = "term-ink",
        TermGreen = "term-green",
        TermBlue = "term-blue",
        TermYellow = "term-yellow",
        // Old, and gone at the end. `look.toml` says what replaces them.
        Shade = "shade",
        ShadeDeep = "shade-deep",
        Edge = "edge",
        FaceUp = "face-up",
        FaceDown = "face-down",
        Arrow = "arrow",
        InkStrip = "ink-strip",
        InkIdle = "ink-idle",
        SearchInkSoft = "search-ink-soft",
        Tab = "tab",
        TabIdle = "tab-idle",
        Kept = "kept",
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
        Control = "control",
        ControlStrong = "control-strong",
        Label = "label",
        Note = "note",
        Clock = "clock",
        Title = "title",
        Heading = "heading",
        Banner = "banner",
        Stripe = "stripe",
        StripeVersion = "stripe-version",
        ScreenNumber = "screen-number",
        ScreenName = "screen-name",
        Sum = "sum",
        Search = "search",
        SearchMark = "search-mark",
        Editor = "editor",
        EditorStrong = "editor-strong",
        Mono = "mono",
        Diff = "diff",
        DiffStrong = "diff-strong",
        // Old, and gone at the end. `look.toml` says what replaces them.
        Small = "small",
        SmallStrong = "small-strong",
        Lead = "lead",
        Header = "header",
        Key = "key",
        Desk = "desk",
        Tab = "tab",
        Badge = "badge",
        DeskbarMenu = "deskbar-menu",
        Welcome = "welcome",
        About = "about",
        CoverClock = "cover-clock",
        CoverDate = "cover-date",
    }
}

names! {
    /// A part of the interface that has a [`Surface`](crate::Surface), from the table `[surface]`.
    Part {
        Window = "window",
        Button = "button",
        ButtonDefault = "button-default",
        Sunk = "sunk",
        Panel = "panel",
        Flat = "flat",
        Held = "held",
        Frame = "frame",
        Title = "title",
        TitlePreview = "title-preview",
        TitleButton = "title-button",
        MenuBar = "menu-bar",
        MenuTitle = "menu-title",
        Menu = "menu",
        MenuItem = "menu-item",
        MenuStripe = "menu-stripe",
        Tip = "tip",
        Balloon = "balloon",
        ToolBar = "tool-bar",
        Tool = "tool",
        Grip = "grip",
        Emblem = "emblem",
        SeparatorDown = "separator-down",
        StatusBar = "status-bar",
        StatusPanel = "status-panel",
        DropDown = "drop-down",
        DropButton = "drop-button",
        Field = "field",
        Plain = "plain",
        Check = "check",
        Radio = "radio",
        Focus = "focus",
        Slider = "slider",
        SliderKnob = "slider-knob",
        Progress = "progress",
        ProgressBar = "progress-bar",
        Group = "group",
        Separator = "separator",
        Sheet = "sheet",
        SheetTab = "sheet-tab",
        ScrollBar = "scroll-bar",
        ScrollTrack = "scroll-track",
        ScrollUp = "scroll-up",
        ScrollDown = "scroll-down",
        ScrollThumb = "scroll-thumb",
        Header = "header",
        HeaderCell = "header-cell",
        Row = "row",
        Item = "item",
        ItemName = "item-name",
        IconLabel = "icon-label",
        DeskLabel = "desk-label",
        Naming = "naming",
        RowTall = "row-tall",
        Pane = "pane",
        PaneTop = "pane-top",
        PaneSide = "pane-side",
        PaneRule = "pane-rule",
        PaneCap = "pane-cap",
        Divider = "divider",
        Banner = "banner",
        BannerRule = "banner-rule",
        Taskbar = "taskbar",
        Start = "start",
        Task = "task",
        Quick = "quick",
        Tray = "tray",
        TraySign = "tray-sign",
        Search = "search",
        SearchField = "search-field",
        SearchRow = "search-row",
        Version = "version",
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
        Storage = "storage",
        StorageCleared = "storage-cleared",
        StorageTemporary = "storage-temporary",
        // Old, and gone at the end. `look.toml` says what replaces them.
        FrameFront = "frame-front",
        FramePreview = "frame-preview",
        Well = "well",
        WellFront = "well-front",
        WellPreview = "well-preview",
        Tab = "tab",
        TabFront = "tab-front",
        TabBehind = "tab-behind",
        TabBehindFront = "tab-behind-front",
        TabTarget = "tab-target",
        TabTemporary = "tab-temporary",
        TabBox = "tab-box",
        TabBoxFront = "tab-box-front",
        Key = "key",
        IconLabelTemporary = "icon-label-temporary",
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
        AlertStrip = "alert-strip",
        Section = "section",
        VersionPushed = "version-pushed",
        VersionHere = "version-here",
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
        /// Selected, in a window without the keyboard.
        Idle = "idle",
        Disabled = "disabled",
        Focus = "focus",
    }
}
