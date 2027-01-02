//! The sizes in `look.toml`. The comments that say what each one is for are there.

use serde::Deserialize;

macro_rules! sizes {
    ($($(#[$doc:meta])* $name:ident { $($field:ident: $kind:ty),* $(,)? })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Deserialize)]
        #[serde(rename_all = "kebab-case", deny_unknown_fields)]
        pub struct $name { $(pub $field: $kind),* }

        impl $name {
            /// Calls `look` with the path and the value of every number.
            pub(crate) fn each(&self, path: &str, look: &mut dyn FnMut(String, f32)) {
                $(Each::each(&self.$field, &format!("{path}.{}", stringify!($field).replace('_', "-")), look);)*
            }
        }
        impl Each for $name {
            fn each(&self, path: &str, look: &mut dyn FnMut(String, f32)) {
                $name::each(self, path, look);
            }
        }
    )*};
}

trait Each {
    fn each(&self, path: &str, look: &mut dyn FnMut(String, f32));
}
impl Each for f32 {
    fn each(&self, path: &str, look: &mut dyn FnMut(String, f32)) {
        look(path.to_owned(), *self);
    }
}
impl<const N: usize> Each for [f32; N] {
    fn each(&self, path: &str, look: &mut dyn FnMut(String, f32)) {
        self.iter().for_each(|v| look(path.to_owned(), *v));
    }
}

sizes! {
    /// All sizes, in logical pixels.
    Sizes {
        sharing: SharingSize,
        unit: f32, control: f32, row: f32, icon_small: f32, icon: f32,
        window: WindowSize, menu: MenuSize, tool: ToolSize, button: ButtonSize,
        field: FieldSize, check: CheckSize, slider: SliderSize, meter: MeterSize, full: FullSize, progress: ProgressSize, group: GroupSize,
        sheet: SheetSize, scroll: ScrollSize, list: ListSize, cells: CellsSize, pane: PaneSize, balloon: BalloonSize,
        switcher: SwitcherSize, projection: ProjectionSize,
        wizard: WizardSize, message: MessageSize, taskbar: TaskbarSize, desk: DeskSize, search: SearchSize,
        software: SoftwareSize, changes: ChangesSize, history: HistorySize, diff: DiffSize, terminal: TerminalSize, settings: SettingsSize,
        solitaire: SolitaireSize,
        mail: MailSize, builds: BuildsSize,
        panel: PanelSize, sheets: SheetsSize, sign_in: SignInSize, calculator: CalculatorSize, events: EventsSize, open: OpenSize,
        system: SystemSize, devices: DevicesSize, loose_keys: LooseKeysSize, printers: PrintersSize, services: ServicesSize, known_holes: KnownHolesSize, keys: KeysSize, keys_parts: KeysPartsSize, graph: GraphSize, tasks: TasksSize,
        minesweeper: MinesweeperSize, paint: PaintSize, viewer: ViewerSize, print: PrintSize,
    }
    SharingSize { edge: f32, height: f32, width: f32, group_width: f32, stop: f32, group_stop: f32, side: f32 }
    /// The list behind `Super+P`.
    ProjectionSize { width: f32, row: f32, drawing: [f32; 2], gap: f32, side: f32, padding: f32, above: f32, mark: [f32; 2], corner: f32 }
    /// Solitaire.
    SolitaireSize {
        card: [f32; 2], corner: f32, above: f32, beside: f32, between: f32, closed: [f32; 2], open: [f32; 2], fan: f32,
        heap: [f32; 2], mark: f32, least: [f32; 2], score: f32, time: f32, decks: f32, options: f32,
    }
    /// System Properties.
    SystemSize { picture: f32, left: f32, above: f32, indent: f32, icon: f32, what: f32, line: f32, lines: f32 }
    /// Everything around what an app shows.
    WindowSize {
        frame: f32, title: f32, title_below: f32, title_left: f32, title_gap: f32, title_right: f32, button: [f32; 2],
        button_top: f32, button_right: f32, button_gap: f32, min_width: f32, min_height: f32,
        drag_after: f32, side: f32, side_outside: f32, grip: f32,
    }
    /// Menus and the menu bar.
    MenuSize {
        bar: f32, title: f32, title_padding: f32, bar_top: f32, emblem: [f32; 2], min_width: f32, padding: f32,
        item: f32, mark: f32, mark_top: f32, mark_left: f32, icon_left: f32, keys_gap: f32, keys_right: f32,
        arrow: f32, arrow_left: f32, sign: f32, sign_right: f32, right: f32, separator: f32, separator_side: f32, separator_line: f32,
        heading: [f32; 2], big_item: f32, big_mark: f32, big_icon_left: f32, big_width: f32, app_item: f32,
        app_mark: f32, app_icon_left: f32, stripe: f32, stripe_gap: f32,
    }
    /// Tool bars and the address row.
    ToolSize {
        bar: f32, line: f32, grip_room: f32, grip: f32, grip_left: f32, grip_inset: f32, height: f32, top: f32,
        padding: f32, gap: f32, words_right: f32, drop: f32, drop_left: f32, drop_right: f32, separator: f32,
        explorer_labels: f32,
        changes_labels: f32,
        separator_side: f32, address: f32,
    }
    /// Buttons.
    ButtonSize {
        min_width: f32, padding: f32, gap: f32, between: f32,
    }
    /// Text fields and drop-downs.
    FieldSize {
        height: f32, padding: f32, drop: [f32; 2], icon_gap: f32, row: f32, row_padding: f32, rows: f32,
    }
    /// Check boxes and round choices.
    CheckSize {
        size: f32, round: f32, gap: f32, row: f32, row_round: f32, top: f32, dot: f32,
    }
    /// Sliders.
    SliderSize {
        height: f32, track: f32, knob: [f32; 2], track_top: f32, knob_top: f32,
        upright: [f32; 2], marks: f32, mark: [f32; 2], mark_beside: f32,
    }
    /// How loud it is right now.
    MeterSize { thick: [f32; 2], light: f32, gap: f32, loud: f32, too_loud: f32 }
    /// How full a disk is.
    FullSize { height: f32, least: f32, low: f32 }
    /// Progress bars.
    ProgressSize {
        height: f32, block: f32, block_gap: f32, height_small: f32,
    }
    /// Etched boxes around controls that belong together.
    GroupSize {
        top: f32, side: f32, bottom: f32, above: f32, title_left: f32, title_padding: f32,
    }
    /// Property sheets.
    SheetSize {
        tab_least: f32, tab_most: f32, tab_close: f32, tab_mark: f32, tab_sign: f32,
        tab: f32, tab_padding: f32, tab_front: f32, tabs_left: f32, page: f32, around: [f32; 2],
    }
    /// Scroll bars.
    ScrollSize {
        width: f32, arrow: f32, thumb_min: f32, step: f32,
    }
    /// Lists, their headers, trees and the status bar below.
    ListSize {
        header: f32, padding: f32, gap: f32, name: f32, top: f32, status: f32,
        status_top: f32, status_gap: f32, status_padding: f32, status_corner: f32, status_min: f32, twig: f32,
    }
    /// Large and small icons.
    CellsSize {
        cell: [f32; 2], top: f32, icon_gap: f32, padding: [f32; 2], small: f32, small_padding: [f32; 2], label: f32,
        thumbnail: f32, mount: f32, mounted: [f32; 2], mounted_icon: f32, tile: [f32; 2], tile_padding: [f32; 4], tile_gap: f32,
    }
    /// What is beside a list.
    PaneSize {
        width: f32, sky: f32, fade: f32, top: f32, left: f32, rule: f32, about: [f32; 4],
        folders: f32, divider: f32,
    }
    /// The box of Alt+Tab.
    SwitcherSize {
        cell: f32, columns: f32, columns_least: f32, rows: f32, line: f32, padding: f32, gap: f32, words: f32,
        words_side: f32,
    }
    /// Balloons.
    BalloonSize {
        padding: [f32; 2], gap: f32, tail: [f32; 2], width: f32,
    }
    /// Wizards.
    WizardSize {
        banner: f32, side: f32, houses: f32, padding: f32, rule: f32, foot: f32,
    }
    /// Message boxes.
    MessageSize {
        icon_gap: f32, padding: [f32; 4], second: f32, buttons: f32, width: f32, height: f32,
    }
    /// The taskbar.
    TaskbarSize {
        height: f32, top: f32, side: f32, button: f32, icon: f32, button_width: f32, button_gap: f32,
        start_padding: [f32; 2], start_gap: f32, quick: f32, tray_padding: f32, tray_gap: f32, tray_step: f32, switcher: f32, level: [f32; 2],
        bell_width: [f32; 3], bell_top: f32, badge_padding: f32, badge_bottom: f32,
        panel_width: f32, panel_padding: f32, panel_overhead: f32, panel_min: f32, panel_max: f32,
    }
    /// Icons on the desktop.
    DeskSize {
        cell: [f32; 2], left: f32, top: f32, label_gap: f32, label_padding: f32,
    }
    /// Search.
    SearchSize {
        width: f32, edge: f32, padding: f32, gap: f32, icon_gap: f32, around: f32, row_padding: f32, row_gap: f32,
        best_gap: f32, detail: f32,
    }
    /// Software.
    SoftwareSize {
        list: f32, field: f32, row: f32, row_gap: f32, row_padding: f32, between: f32, detail_gap: f32,
        detail_icon: f32, picture: f32, settings: f32, repositories: f32, settings_padding: f32, form_gap: f32,
        form_padding: f32, check_indent: f32,
    }
    /// Your changes.
    ChangesSize {
        padding: f32, heading_left: f32, heading_below: f32, change: f32, change_least: f32, place: f32, time: f32, list_min: f32,
        message_above: f32, gap: f32, button: f32, box_above: f32, box_padding: [f32; 4], line: f32, line_gap: f32,
        progress: f32,
    }
    /// History.
    HistorySize {
        row: f32, line_left: f32, line_width: f32, version: f32, day: f32, message: f32, message_least: f32, computer: f32, effect: f32,
        list_margin: [f32; 4], list_min: f32, about: f32, about_margin: [f32; 4], about_padding: [f32; 4],
        between: f32, foot: [f32; 4], button: f32, progress: f32,
    }
    /// Differences between two files.
    DiffSize {
        left: f32, right: f32, file: [f32; 2], context: f32,
    }
    /// The cells of Terminal.
    TerminalSize {
        letter: f32, wide: f32, high: f32, line: f32, rule: f32, inset: [f32; 2], root: f32,
    }
    /// Control Panel.
    SettingsSize {
        padding: [f32; 2], gap: f32, label: f32, label_gap: [f32; 2],
        preview: [f32; 2], saver: [f32; 2], desk_plan: f32, pie: [f32; 2], pie_height: f32, dial: f32, day: f32,
    }
    /// Control Panel.
    PanelSize {
        least: [f32; 2], pane_least: f32, also_least: f32,
        sheet: [f32; 2], address: f32,
    }
    /// The pages of Control Panel in windows of their own.
    SheetsSize {
        wifi: [f32; 2], bluetooth: [f32; 2], tailscale: [f32; 2], display: [f32; 2], time: [f32; 2],
        shortcuts: [f32; 2], services: [f32; 2], storage: [f32; 2], power: [f32; 2], users: [f32; 2],
        git: [f32; 2], sound: [f32; 2], volume: [f32; 2], mouse: [f32; 2], keyboard: [f32; 2], region: [f32; 2],
        permissions: [f32; 2], protected: [f32; 2], default_apps: [f32; 2], security: [f32; 2], app: [f32; 2],
    }
    /// Signing in and the lock screen.
    SignInSize {
        window: [f32; 2], banner: f32, padding: [f32; 4], label: f32, line_gap: f32, language: [f32; 2], button: f32,
        picture: f32, picture_gap: f32, label_beside: f32,
    }
    /// Paint.
    PaintSize {
        tool: f32, options: [f32; 2], line: f32, color: f32, chosen: [f32; 2], bar: f32, mixer: [f32; 2], strip: f32,
    }
    /// Calculator.
    CalculatorSize {
        key: [f32; 2], gap: f32, beside_memory: f32, display: f32, sign: f32, above: f32, padding: f32,
    }
    /// Picture Viewer.
    ViewerSize {
        window: [f32; 2], least: [f32; 2], row: f32, gap: f32, properties: f32,
    }
    /// Lines of what was measured, and the gauge beside them.
    GraphSize { step: f32, field: f32, gauge_bar: [f32; 2], gauge_gap: f32, gauge_above: f32 }
    /// Task Manager.
    TasksSize {
        least: [f32; 2], new: f32, sum: f32, name: f32, pid: f32, cpu: f32, time: f32, memory: f32, more: f32,
        status: f32, when: f32, what: f32, panel: [f32; 2], gauge: f32, fact: f32,
    }
    /// Device Manager.
    DevicesSize {
        sum: f32, label: f32, fact: f32,
    }
    /// Keys in your files.
    LooseKeysSize {
        width: f32, list: f32, most: f32, what: f32, place: [f32; 2], since: f32,
    }
    /// Printers.
    PrintersSize {
        found: f32, makers: f32, models: f32, name: f32,
        place: f32, needs: f32, document: f32, state: f32, pages: f32, kilobytes: f32, since: f32, label: f32, fact: f32, state_line: f32,
    }
    /// The print window.
    PrintSize { window: [f32; 2], words: f32, left: f32, page: [f32; 2], shadow: f32, copies: f32, which: f32, turn: f32 }
    /// Services.
    ServicesSize {
        name: f32, about: f32, state: f32, starts: f32, memory: f32, running: f32, total: f32, label: f32, time: f32, line: f32,
    }
    /// Minesweeper.
    MinesweeperSize {
        field: f32, around: f32, above: [f32; 2], digit: [f32; 2], line: f32, face: f32,
        number: f32, custom: f32, best: f32, time: [f32; 2], name: f32,
    }
    /// Build Monitor and Build server settings.
    BuildsSize {
        window: [f32; 2], least: [f32; 2], server: [f32; 2], connect: f32, history: [f32; 2], report: f32,
        project: f32, command: f32, state: f32, branch: f32, machine: f32, date: f32, time: f32,
        number: f32, title: f32, graph: f32, bar: f32, filter: f32, gap: f32, inset: f32, detail: f32,
    }
    /// Mail.
    MailSize {
        window: [f32; 2], least: [f32; 2], inbox: f32, narrow: f32, reading: f32, letter: f32,
        account: f32, reply: [f32; 2], conflict: f32, status: f32,
    }
    /// Known holes.
    KnownHolesSize {
        package: f32, what: f32, fixed: f32, project: f32, about: f32,
    }
    /// Doma Keys.
    KeysSize {
        window: [f32; 2], least: [f32; 2], side: f32, side_apps: f32, side_range: [f32; 2], below: f32, below_log: f32, below_look: f32,
        below_range: [f32; 2], status: f32, around: f32, strip: f32, list_least: f32,
        items: [f32; 4], log: [f32; 5], used_time: f32, allowed: [f32; 5], look_at: [f32; 2], earlier: [f32; 4],
        button: f32, clock: f32, long_shown: f32, editor: f32, label: f32, note: f32, long: f32, lines: f32, unlock: f32, words: f32,
        options: f32, move_in_window: f32, move_in: [f32; 3], move_in_list: f32, move_in_about: f32,
    }
    /// The smaller windows of Doma Keys: Import, Export, Generator and leaked passwords.
    KeysPartsSize {
        import: [f32; 2], name: f32, kind: f32, about: f32, left_out: f32, export: f32, indent: f32, keys: f32,
        generator: f32, password: f32, count: f32, leaks: f32, leaked: [f32; 3], leaked_list: f32,
        words: f32, computers_window: f32, computers: f32, last_change: f32, back_window: f32, back: [f32; 2], back_list: f32,
        one_password: [f32; 2], vaults: [f32; 2], difference: f32,
    }
    /// Event Viewer.
    EventsSize {
        tree: f32, kind: f32, date: f32, time: f32, source: f32, message: f32, gap: f32, strip: [f32; 2], filter: f32, field: f32,
        row: f32, description: f32, help: f32, text: f32,
        root_time: f32, root_program: f32, root_by: f32, root_answer: f32,
    }
    /// The size of a new window, without its frame.
    OpenSize {
        explorer: [f32; 2], properties: [f32; 2], software: [f32; 2], solitaire: [f32; 2], control_panel: [f32; 2], history: [f32; 2],
        changes: [f32; 2], diff: [f32; 2], updates: [f32; 2], system: [f32; 2],
        origin: [f32; 2],
        welcome: [f32; 2], install: [f32; 2], get_changes: [f32; 2], git_author: f32,
        source: [f32; 2], include: [f32; 2],
        rename: [f32; 2],
        notepad: [f32; 2],
        devices: [f32; 2], printers: [f32; 2], services: [f32; 2], service: [f32; 2], known_holes: [f32; 2], queue: [f32; 2], printer: [f32; 2], add_printer: [f32; 2], app_wizard: [f32; 2], events: [f32; 2], device: [f32; 2], tasks: [f32; 2], process: [f32; 2],
    }
}
