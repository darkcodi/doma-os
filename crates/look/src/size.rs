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
        unit: f32, control: f32, row: f32, icon_small: f32, icon: f32, icon_large: f32, corner: f32, icon_medium: f32,
        icon_desk: f32, glyph: f32, window: WindowSize, menu: MenuSize, tool: ToolSize, button: ButtonSize,
        field: FieldSize, check: CheckSize, slider: SliderSize, progress: ProgressSize, group: GroupSize,
        sheet: SheetSize, scroll: ScrollSize, list: ListSize, cells: CellsSize, pane: PaneSize, balloon: BalloonSize,
        switcher: SwitcherSize,
        wizard: WizardSize, message: MessageSize, taskbar: TaskbarSize, desk: DeskSize, search: SearchSize,
        software: SoftwareSize, changes: ChangesSize, history: HistorySize, diff: DiffSize, settings: SettingsSize,
        sign_in: SignInSize, editor: EditorSize, terminal: TerminalSize, viewer: ViewerSize, open: OpenSize,
        preview: PreviewSize, tab: TabSize, drop_down: DropDownSize, alert: AlertSize, files: FilesSize,
        deskbar: DeskbarSize, cover: CoverSize,
    }
    /// Everything around what an app shows.
    WindowSize {
        frame: f32, title: f32, title_below: f32, title_left: f32, title_gap: f32, title_right: f32, button: [f32; 2],
        button_top: f32, button_right: f32, button_gap: f32, corner: f32, min_width: f32, min_height: f32,
        cascade: f32, drag_after: f32, side: f32, side_outside: f32, grip: f32, margin: f32, below_tab: f32,
        border: f32, well: f32, grip_mark: f32, grip_inset: f32,
    }
    /// Menus and the menu bar.
    MenuSize {
        bar: f32, title: f32, title_padding: f32, bar_top: f32, emblem: [f32; 2], min_width: f32, padding: f32,
        item: f32, mark: f32, mark_top: f32, mark_left: f32, icon_left: f32, keys_gap: f32, keys_right: f32,
        arrow: f32, arrow_left: f32, right: f32, separator: f32, separator_side: f32, separator_line: f32,
        heading: [f32; 2], big_item: f32, big_mark: f32, big_icon_left: f32, big_width: f32, app_item: f32,
        app_mark: f32, app_icon_left: f32, stripe: f32, stripe_gap: f32,
        item_left: f32, item_left_icons: f32, item_right: f32, icon_gap: f32,
    }
    /// Tool bars and the address row.
    ToolSize {
        bar: f32, line: f32, grip_room: f32, grip: f32, grip_left: f32, grip_inset: f32, height: f32, top: f32,
        padding: f32, gap: f32, words_right: f32, drop: f32, drop_left: f32, drop_right: f32, separator: f32,
        separator_side: f32, address: f32,
    }
    /// Buttons.
    ButtonSize {
        min_width: f32, padding: f32, gap: f32, between: f32, icon_width: f32, padding_small: f32, default_side: f32,
    }
    /// Text fields and drop-downs.
    FieldSize {
        height: f32, padding: f32, drop: [f32; 2], icon_gap: f32, row_min: f32,
    }
    /// Check boxes and round choices.
    CheckSize {
        size: f32, round: f32, gap: f32, row: f32, row_round: f32, top: f32, cross: f32, dot: f32,
    }
    /// Sliders.
    SliderSize {
        height: f32, track: f32, knob: [f32; 2], notch: f32, track_top: f32, knob_top: f32,
    }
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
        tab: f32, tab_padding: f32, tab_front: f32, tabs_left: f32, page: f32, around: [f32; 2], above_buttons: f32,
    }
    /// Scroll bars.
    ScrollSize {
        width: f32, arrow: f32, thumb_min: f32, step: f32, triangle: [f32; 2], lines: f32, lines_side: f32,
    }
    /// Lists, their headers, trees and the status bar below.
    ListSize {
        header: f32, padding: f32, gap: f32, name_padding: f32, name: f32, item_left: f32, top: f32, status: f32,
        status_top: f32, status_gap: f32, status_padding: f32, status_corner: f32, status_min: f32, twig: f32, twig_box: f32,
        item_padding: f32, status_left: f32, status_right: f32,
    }
    /// Large and small icons.
    CellsSize {
        cell: [f32; 2], top: f32, icon_gap: f32, padding: [f32; 2], small: f32, small_padding: [f32; 2], label: f32,
    }
    /// What is beside a list.
    PaneSize {
        width: f32, sky: f32, fade: f32, top: f32, left: f32, heading_gap: f32, rule: f32, about: [f32; 4],
        folders: f32, cap: f32, divider: f32,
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
        height: f32, top: f32, side: f32, button: f32, button_width: f32, button_gap: f32, start_padding: [f32; 2],
        start_gap: f32, quick: f32, tray_padding: f32, tray_gap: f32, tray_step: f32, switcher: f32, level: [f32; 2],
    }
    /// Icons on the desktop.
    DeskSize {
        cell: [f32; 2], left: f32, top: f32, label_gap: f32, label_padding: f32, icon_width: f32, icon_right: f32,
        step: f32, trash_bottom: f32,
    }
    /// Search.
    SearchSize {
        width: f32, edge: f32, padding: f32, gap: f32, icon_gap: f32, around: f32, row_padding: f32, row_gap: f32,
        best_gap: f32, detail: f32,
    }
    /// Software.
    SoftwareSize {
        list: f32, field: f32, row: f32, row_gap: f32, row_padding: f32, between: f32, detail_gap: f32,
        detail_icon: f32, picture: f32,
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
    /// Settings.
    SettingsSize {
        pages: f32, page_row: f32, pages_gap: f32, padding: [f32; 2], gap: f32, label: f32, label_gap: [f32; 2],
        preview: [f32; 2], desk_plan: f32, pie: [f32; 2], pie_height: f32,
    }
    /// Signing in and the lock screen.
    SignInSize {
        window: [f32; 2], banner: f32, padding: [f32; 4], label: f32, line_gap: f32, language: [f32; 2], button: f32,
        fade: f32,
    }
    /// The text editor.
    EditorSize {
        padding: [f32; 2],
    }
    /// The terminal.
    TerminalSize {
        padding: [f32; 2], cursor: [f32; 2],
    }
    /// The viewer.
    ViewerSize {
        margin: f32,
    }
    /// The size of a new window, without its frame.
    OpenSize {
        explorer: [f32; 2], properties: [f32; 2], software: [f32; 2], settings: [f32; 2], history: [f32; 2],
        changes: [f32; 2], diff: [f32; 2], updates: [f32; 2], share: [f32; 2], about: [f32; 2], origin: [f32; 2],
        trash: [f32; 2], cleared: [f32; 2], terminal: [f32; 2], editor: [f32; 2], viewer: [f32; 2], preview: [f32; 2],
        welcome: [f32; 2], install: [f32; 2], installer: [f32; 2], get_changes: [f32; 2], layout: [f32; 2],
        source: [f32; 2], files: [f32; 2], folder: [f32; 2], folder_icons: [f32; 2], include: [f32; 2],
        include_warning: [f32; 2], earlier: [f32; 2], rename: [f32; 2],
    }
    /// Old: the frame around someone else's desktop.
    PreviewSize {
        bar: f32, frame: f32, gap: f32,
    }
    /// Old: the tab of a window.
    TabSize {
        height: f32, behind: f32, overlap: f32, padding: f32, padding_bottom: f32, gap: f32, title_max: f32,
        close: f32, zoom_width: f32, zoom_height: f32, zoom_back: [f32; 2], zoom_front: [f32; 2], box_behind: f32,
    }
    /// Old: buttons that open a choice.
    DropDownSize {
        left: f32, right: f32, gap: f32, arrow: [f32; 2], arrow_right: f32, arrow_top: f32,
    }
    /// Old: questions.
    AlertSize {
        strip: f32, strip_wide: f32, icon_left: f32, icon_top: f32, body: [f32; 4], width: f32, height: f32,
    }
    /// Old: folder windows.
    FilesSize {
        name_min: f32, kept: f32, repository: f32, size: f32, changed: f32, icon_gap: f32, kept_below: f32,
        temporary_below: f32, ledge: f32, ledge_whole: f32, ledge_line: f32, ledge_gap: f32, kept_line: f32, peg: f32,
        peg_gap: f32, cell: [f32; 2], cell_top: f32, cell_gap: f32, cells_gap: [f32; 2], cells_padding: [f32; 2],
        label_padding: f32,
    }
    /// Old: the bar before the taskbar.
    DeskbarSize {
        width: f32, bottom: f32, left: f32, menu: f32, menu_left: f32, menu_right: f32, menu_gap: f32, tray: f32,
        tray_left: f32, tray_right: f32, tray_glyph: f32, tray_gap: f32, side_left: f32, side_right: f32,
        above_part: f32, changes: f32, changes_padding: [f32; 2], changes_gap: f32, badge: [f32; 2],
        badge_padding: f32, progress_above: f32, progress_below: f32, workspaces: f32, workspaces_gap: f32,
        workspaces_above: f32, apps_above: f32, apps_padding: f32, app: f32, app_padding: f32, app_gap: f32,
        window: f32, window_left: f32, level: [f32; 2],
    }
    /// Old: the greeter and the lock screen.
    CoverSize {
        window: [f32; 2], window_below: f32, clock_above: f32, tab_padding: f32, corner: [f32; 2], who: [f32; 2],
        fade: f32,
    }
}
