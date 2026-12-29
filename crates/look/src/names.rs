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
        Sharing = "sharing",
        SharedEdge = "shared-edge",
        BehindQuestion = "behind-question",
        Unread = "unread",
        Face = "face",
        Light = "light",
        Shadow = "shadow",
        Dark = "dark",
        Doc = "doc",
        Desk = "desk",
        Night = "night",
        // A private window of Firefox, see nix/firefox.
        Private = "private",
        PrivateFrom = "private-from",
        PrivateTo = "private-to",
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
        StorageTemporary = "storage-temporary",
        StorageCleared = "storage-cleared",
        StorageFree = "storage-free",
        GraphGround = "graph-ground",
        GraphGrid = "graph-grid",
        GraphLine = "graph-line",
        GraphOther = "graph-other",
        HeatNone = "heat-none",
        HeatLow = "heat-low",
        HeatMiddle = "heat-middle",
        HeatHigh = "heat-high",
        OnLightBlack = "on-light-black",
        OnLightRed = "on-light-red",
        OnLightGreen = "on-light-green",
        OnLightYellow = "on-light-yellow",
        OnLightBlue = "on-light-blue",
        OnLightMagenta = "on-light-magenta",
        OnLightCyan = "on-light-cyan",
        OnLightWhite = "on-light-white",
        OnLightBrightBlack = "on-light-bright-black",
        OnLightBrightRed = "on-light-bright-red",
        OnLightBrightGreen = "on-light-bright-green",
        OnLightBrightYellow = "on-light-bright-yellow",
        OnLightBrightBlue = "on-light-bright-blue",
        OnLightBrightMagenta = "on-light-bright-magenta",
        OnLightBrightCyan = "on-light-bright-cyan",
        OnLightBrightWhite = "on-light-bright-white",
        OnDarkBlack = "on-dark-black",
        OnDarkRed = "on-dark-red",
        OnDarkGreen = "on-dark-green",
        OnDarkYellow = "on-dark-yellow",
        OnDarkBlue = "on-dark-blue",
        OnDarkMagenta = "on-dark-magenta",
        OnDarkCyan = "on-dark-cyan",
        OnDarkWhite = "on-dark-white",
        OnDarkBrightBlack = "on-dark-bright-black",
        OnDarkBrightRed = "on-dark-bright-red",
        OnDarkBrightGreen = "on-dark-bright-green",
        OnDarkBrightYellow = "on-dark-bright-yellow",
        OnDarkBrightBlue = "on-dark-bright-blue",
        OnDarkBrightMagenta = "on-dark-bright-magenta",
        OnDarkBrightCyan = "on-dark-bright-cyan",
        OnDarkBrightWhite = "on-dark-bright-white",
        BehindGreen = "behind-green",
        BehindYellow = "behind-yellow",
        BehindCyan = "behind-cyan",
        Table = "table",
        TableLine = "table-line",
        TableSign = "table-sign",
        CardPaper = "card-paper",
        CardEdge = "card-edge",
        CardRed = "card-red",
        CardBlack = "card-black",
        CardFrameRed = "card-frame-red",
        CardFrameBlack = "card-frame-black",
        Found = "found",
        FoundNow = "found-now",
        FoundInk = "found-ink",
        Mines1 = "mines-1",
        Mines2 = "mines-2",
        Mines3 = "mines-3",
        Mines4 = "mines-4",
        Mines5 = "mines-5",
        Mines6 = "mines-6",
        Mines7 = "mines-7",
        Mines8 = "mines-8",
        MinesLit = "mines-lit",
        MinesUnlit = "mines-unlit",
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
        Sign = "sign",
        Unread = "unread",
        Title = "title",
        Heading = "heading",
        Banner = "banner",
        Stripe = "stripe",
        StripeVersion = "stripe-version",
        ScreenNumber = "screen-number",
        ScreenName = "screen-name",
        ScreenMark = "screen-mark",
        Mono = "mono",
        Diff = "diff",
        DiffStrong = "diff-strong",
    }
}

names! {
    /// A part of the interface that has a [`Surface`](crate::Surface), from the table `[surface]`.
    Part {
        Window = "window",
        Button = "button",
        ButtonDefault = "button-default",
        Sunk = "sunk",
        Ground = "ground",
        Panel = "panel",
        Flat = "flat",
        Held = "held",
        Frame = "frame",
        Title = "title",
        TitlePreview = "title-preview",
        TitleButton = "title-button",
        Outline = "outline",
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
        /// The choices below it.
        DropList = "drop-list",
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
        Thumbnail = "thumbnail",
        Naming = "naming",
        Pane = "pane",
        PaneTop = "pane-top",
        PaneSide = "pane-side",
        PaneRule = "pane-rule",
        PaneCap = "pane-cap",
        Divider = "divider",
        Places = "places",
        Place = "place",
        Banner = "banner",
        BannerRule = "banner-rule",
        WizardSide = "wizard-side",
        WizardPage = "wizard-page",
        Taskbar = "taskbar",
        Start = "start",
        Task = "task",
        TaskCalls = "task-calls",
        Quick = "quick",
        Tray = "tray",
        TraySign = "tray-sign",
        Version = "version",
        Diff = "diff",
        DiffFile = "diff-file",
        DiffAdded = "diff-added",
        DiffRemoved = "diff-removed",
        Picture = "picture",
        Preview = "preview",
        DeskPlan = "desk-plan",
        Screen = "screen",
        Warning = "warning",
        Strip = "strip",
        KeyNumber = "key-number",
        KeyOperation = "key-operation",
        MinesField = "mines-field",
        MinesOpen = "mines-open",
        MinesHit = "mines-hit",
        MinesHollow = "mines-hollow",
        MinesCounter = "mines-counter",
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
