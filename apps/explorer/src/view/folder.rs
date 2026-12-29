//! What is in a folder: as icons, as a list or with details, and the words beside it.

use crate::disk::read::Entry;
use crate::home::Home;
use crate::kinds::Kind;
use crate::model::{COLUMNS, Explorer, Folder, Place, Reading, Rename, Row, Sort, View as Shape};
use crate::rules::Repo;
use crate::words::Now;
use doma_toolkit::*;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// The Git sign always means included. The lock adds encryption to it.
fn marked(picture: View, file: &Row, view: Shape, cx: &ViewCx) -> View {
    if !file.repo.is_in() {
        return picture;
    }
    let side = cx.look().size.icon_small;
    let mark = |image: &str, words: &str| {
        // Search results can have the same name in different folders.
        let path = file.id.strip_prefix("explorer.item.").unwrap_or(&file.id);
        icon(image, side)
            .id(format!("explorer.{image}.{path}"))
            .role(Kit::Image)
            .name(words)
            .tooltip(words)
    };
    let git = mark("git", "Included in the repository");
    let lock = (file.repo == Repo::Encrypted).then(|| mark("lock", "Encrypted in the repository"));
    match view {
        Shape::LargeIcons => {
            // Leave as much room on the left so the icon still sits above the name.
            let marks = column([lock.unwrap_or_else(|| gap(side)), git]).rigid();
            row([View::new().width(side).rigid(), picture, marks])
                .align(Align::End)
                .gap(2.0)
        }
        Shape::Thumbnails => {
            let sizes = &cx.look().size.cells;
            let marks = column([lock.unwrap_or_else(|| gap(side)), git]).rigid();
            let top = sizes.top + sizes.mount - 2.0 * side;
            row([picture, marks.margins(top, 0.0, 0.0, 0.0)])
                .align(Align::Start)
                .gap(2.0)
        }
        // Only one line fits beside an icon of 16.
        _ => row([picture, git])
            .children(lock)
            .align(Align::Center)
            .gap(2.0)
            .rigid(),
    }
}

/// The ID of the files in a window, however they show.
pub const LIST: &str = "explorer.list";
/// The field in the place of a name.
pub const NAME: &str = "explorer.rename.name";

/// The name of the icon for a kind of file.
pub fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "folder",
        Kind::Text => "text",
        Kind::Settings => "toml",
        Kind::Image => "image",
        Kind::Video => "video",
        Kind::Audio => "audio",
        Kind::Table => "table",
        Kind::Pdf => "pdf",
        Kind::Document => "document",
        Kind::Slides => "slides",
        Kind::Model => "model",
        Kind::Archive => "archive",
        Kind::Key => "key-file",
        Kind::Font => "font",
        Kind::Program => "program",
        Kind::Disk => "disk-image",
        Kind::Other => "file",
    }
}

/// The icon of something in a folder. Downloads, Music and the like have their own.
pub fn icon_for(home: &Home, folder: &Folder, entry: &Entry, kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => home.icon(&folder.path.join(entry.target_or_name())),
        kind => icon_of(kind),
    }
}

/// All 3MF files share the usual app's icon. Until it is ready, keep the model icon.
#[derive(Clone, Copy)]
pub struct ModelLogo<'a> {
    pub app: Option<&'a crate::model::AppIcon>,
    pub pictures: &'a doma_taskbar::pictures::Pictures,
}

impl ModelLogo<'_> {
    pub fn apply(self, icon: &mut Icon, path: &std::path::Path) -> Option<Arc<Picture>> {
        use crate::model::AppIcon;
        if icon.name != Kind::Model.icon() || !crate::kinds::is_3mf(path) {
            return None;
        }
        match self.app? {
            AppIcon::Look(name) if name != "app" => icon.name.clone_from(name),
            AppIcon::File(path) => return self.pictures.get(path),
            _ => {}
        }
        None
    }

    pub fn show(self, mut icon: Icon, path: &std::path::Path, link: bool) -> View {
        let logo = self.apply(&mut icon, path);
        picture(icon, link, logo)
    }
}

/// An icon with everything on it that says something about the file: the clock, and the arrow of a link.
pub fn picture(icon: Icon, link: bool, image: Option<Arc<Picture>>) -> View {
    if let Some(image) = image {
        let size = icon.size;
        let clock = icon
            .temporary
            .then(|| doma_toolkit::icon("badge-clock", size).at(0.0, 0.0));
        let arrow = link.then(|| link_arrow(size, icon.temporary));
        return stack([thumbnail(Some(image), icon)])
            .children(clock)
            .children(arrow)
            .rigid();
    }
    match link {
        true => link_icon(icon),
        false => icon_as(icon),
    }
}

/// What the files in a window are drawn with.
pub struct Drawing<'a> {
    pub files: &'a Explorer,
    pub folder: &'a Folder,
    pub selection: &'a Selection,
    pub renaming: Option<&'a Rename>,
    pub small: &'a Thumbnails,
    pub logo: ModelLogo<'a>,
}

impl Drawing<'_> {
    /// The files, or why there are none.
    pub fn view(&self, cx: &ViewCx) -> View {
        let folder = self.folder;
        let say = |id: &str, words: &str| {
            // Nothing to select, but the ground still opens its menu.
            let words = label(id, words).soft().wrapped();
            stack([
                self.items(cx),
                column([words])
                    .align(Align::Center)
                    .pinned(24.0, 48.0, 24.0, Len::Auto),
            ])
            .grow()
        };
        match &folder.reading {
            Reading::Failed(why) => {
                let name = self
                    .files
                    .name_of_place(&Place::Folder(folder.path.clone()));
                column([
                    paragraph(format!("{name} can't be opened.")),
                    label("explorer.problem", why.as_str()).soft().wrapped(),
                    button("explorer.try-again", "Try again").margins(12.0, 0.0, 0.0, 0.0),
                ])
                .align(Align::Center)
                // As far down as the words of an empty folder.
                .paddings(48.0, 24.0, 24.0, 24.0)
                .grow()
            }
            Reading::Slow if folder.entries.is_empty() => match folder.finding {
                Some(_) => say("explorer.reading", "Searching"),
                None => say("explorer.reading", "Still reading this folder"),
            },
            Reading::Ready if folder.count() == 0 => match folder.finding {
                Some(_) => say("explorer.empty", "Nothing here has such a name"),
                None => say("explorer.empty", "This folder is empty"),
            },
            _ => self.items(cx),
        }
    }

    fn items(&self, cx: &ViewCx) -> View {
        let now = Now(cx.now().clone());
        let view = match self.folder.look.view {
            Shape::Details => self.details(&now, cx),
            Shape::Thumbnails => self.icons(IconView::Thumbnails, &now, cx),
            Shape::LargeIcons => self.icons(IconView::Large, &now, cx),
            Shape::SmallIcons => self.icons(IconView::Small, &now, cx),
            Shape::List => self.icons(IconView::List, &now, cx),
        };
        view.with_menu().first_focus().bar_when_needed()
    }

    fn row(&self, at: usize, now: &Now) -> Option<(&Entry, Row)> {
        let entry = self.folder.at(at)?;
        Some((entry, self.files.row(self.folder, entry, now)))
    }

    /// The field, if this is what gets another name.
    fn field(&self, entry: &Entry, cx: &ViewCx) -> Option<View> {
        let rename = self.renaming?;
        let own = self.folder.path.join(&entry.name) == rename.path;
        own.then(|| rename_field(NAME, rename.name.as_str(), cx))
    }

    /// The icon of 16 and the name, or the field for it.
    fn named(&self, entry: &Entry, row_: &Row, cx: &ViewCx) -> View {
        let icon = Icon {
            name: icon_for(self.files.home(), self.folder, entry, row_.kind).into(),
            size: cx.look().size.icon_small,
            temporary: row_.temporary,
            dims: true,
        };
        let icon = marked(
            self.logo.show(icon, entry.target_or_name(), row_.link),
            row_,
            self.folder.look.view,
            cx,
        );
        match self.field(entry, cx) {
            None => named_with(icon, row_.name.as_str()).when(row_.cut || row_.broken, View::soft),
            Some(field) => renamed(icon, field),
        }
    }

    fn icons(&self, view: IconView, now: &Now, cx: &ViewCx) -> View {
        let look = &self.folder.look;
        let title = self.files.home().title(&self.folder.path);
        let icons = Icons::new(LIST, self.folder.count())
            .name(title)
            .view(view)
            .selection(self.selection)
            .many()
            .typing()
            .files()
            .carries()
            .accepts(&[FILES]);
        let icons = if view == IconView::Large {
            let entries = self.folder.shown().enumerate();
            icons.free(entries.filter_map(|(at, entry)| {
                let (x, y) = look.places.get(entry.text()?)?;
                Some((at, (*x as f32, *y as f32)))
            }))
        } else {
            icons
        };
        icons.show(cx, |at| {
            let Some((entry, row)) = self.row(at, now) else {
                return View::new();
            };
            let cell = match view {
                IconView::Thumbnails => self.framed(entry, &row, cx),
                IconView::Large => self.cell(entry, &row, cx),
                IconView::Small | IconView::List | IconView::Tiles => self.named(entry, &row, cx),
            };
            item(cell, &row)
        })
    }

    /// An icon of 32 or the picture itself, with the name below.
    fn cell(&self, entry: &Entry, row_: &Row, cx: &ViewCx) -> View {
        let size = cx.look().size.icon;
        let mut icon_ = Icon {
            name: icon_for(self.files.home(), self.folder, entry, row_.kind).into(),
            size,
            temporary: row_.temporary,
            dims: true,
        };
        let small = self
            .small(entry, row_.kind, size, cx)
            .or_else(|| self.logo.apply(&mut icon_, entry.target_or_name()));
        let shown = picture(icon_, row_.link, small);
        let shown = marked(shown, row_, Shape::LargeIcons, cx);
        let cell = match self.field(entry, cx) {
            Some(field) => renamed_cell(shown, field, cx),
            None => picture_cell(shown, &row_.name, cx),
        };
        cell.when(row_.cut || row_.broken, View::soft)
    }

    /// The picture in a frame, or the icon of what isn't one.
    fn framed(&self, entry: &Entry, row_: &Row, cx: &ViewCx) -> View {
        let mut icon = Icon {
            name: icon_for(self.files.home(), self.folder, entry, row_.kind).into(),
            size: cx.look().size.cells.mounted_icon,
            temporary: row_.temporary,
            dims: true,
        };
        let picture = self
            .small(entry, row_.kind, cx.look().size.cells.thumbnail, cx)
            .or_else(|| self.logo.apply(&mut icon, entry.target_or_name()));
        let cell = match self.field(entry, cx) {
            Some(field) => renamed_thumbnail(picture, icon, row_.link, field, cx),
            None => thumbnail_cell(picture, icon, row_.link, &row_.name, cx),
        };
        marked(cell, row_, Shape::Thumbnails, cx).when(row_.cut || row_.broken, View::soft)
    }

    /// The small picture of a file, once it is there.
    fn small(&self, entry: &Entry, kind: Kind, size: f32, cx: &ViewCx) -> Option<Arc<Picture>> {
        small_of(self.small, self.folder, entry, kind, size, cx)
    }

    fn details(&self, now: &Now, cx: &ViewCx) -> View {
        let columns = columns(self.files, self.folder).fit(cx, LIST);
        List::new(LIST, self.folder.count())
            .name(self.files.home().title(&self.folder.path))
            .columns(&columns)
            .selection(self.selection)
            .many()
            .typing()
            .files()
            .carries()
            .accepts(&[FILES])
            .show(cx, |at| {
                let Some((entry, row)) = self.row(at, now) else {
                    return View::new();
                };
                let after = match row.percent {
                    Some(percent) => progress("", "Copying", f64::from(percent) / 100.0),
                    None => text(row.after_restart).when(row.after_restart == "Kept", |words| {
                        words.ink(Paint::InkOff)
                    }),
                };
                let mut cells = vec![self.named(entry, &row, cx)];
                if self.folder.finding.is_some() {
                    cells.push(text(row.place.as_str()));
                }
                let mut after = Some(after);
                let shown = self.files.habits().columns_shown();
                cells.extend(shown.map(|column| match column.sort {
                    Sort::Name => View::new(),
                    Sort::Size => text(row.size.as_str()),
                    Sort::Items => text(row.items.as_str()),
                    Sort::Type => text(entry.kind.words()),
                    Sort::Changed => text(row.changed.as_str()),
                    Sort::Created => text(row.created.as_str()),
                    Sort::AfterRestart => after.take().unwrap_or_default(),
                    Sort::Repository => text(row.repo.words()),
                }));
                item(columns.row(cx, cells), &row)
            })
    }
}

/// What a file is for tests, screen readers and menus, however it looks.
fn item(view: View, row: &Row) -> View {
    view.id(row.id.as_str())
        .role(if row.folder { Role::Folder } else { Role::File })
        .name(row.name.as_str())
        .value(row.value)
        .busy(row.percent.is_some())
        .with_menu()
        .when(row.folder, View::takes_drops)
}

/// The columns of the details, as wide as somebody has pulled them.
fn columns(files: &Explorer, folder: &Folder) -> Columns {
    let mut all = vec![Column::new("name", "Name", 176.0).gives(130.0)];
    if folder.finding.is_some() {
        all.push(Column::new("place", "In folder", 120.0).unsorted());
    }
    all.extend(files.habits().columns_shown().map(|column| {
        let new = Column::new(column.id, column.title, column.width);
        if column.right { new.right() } else { new }
    }));
    let columns = Columns::new(all)
        .restored(&files.habits().columns)
        .with_names_menu();
    let sort = COLUMNS
        .iter()
        .find(|column| column.sort == folder.look.sort);
    let sort = sort.map_or("name", |column| column.id);
    match folder.look.backwards {
        true => columns.sorted_backwards_by(sort),
        false => columns.sorted_by(sort),
    }
}

/// Which order a column stands for.
pub fn sort_of(column: &str) -> Sort {
    let column = COLUMNS.iter().find(|known| known.id == column);
    column.map_or(Sort::Name, |column| column.sort)
}

/// The clock of the large icons by itself, beside the first line of its words.
fn clock() -> View {
    // It is in the lower left corner of a picture of 32.
    stack([icon("badge-clock", 32.0).at(0.0, -17.0)])
        .size(16.0, 16.0)
        .rigid()
}

/// The small picture of a file, once it is there. Asking for it is what loads it.
fn small_of(
    small: &Thumbnails,
    folder: &Folder,
    entry: &Entry,
    kind: Kind,
    size: f32,
    cx: &ViewCx,
) -> Option<Arc<Picture>> {
    if kind != Kind::Image {
        return None;
    }
    let changed = Duration::from_secs(entry.changed.try_into().unwrap_or(0));
    let changed = SystemTime::UNIX_EPOCH + changed;
    small.get(cx, &folder.path.join(&entry.name), changed, size)
}

/// How large the picture of a selected picture is in the side pane.
const PREVIEW: f32 = 144.0;

/// What the pane says about the selection, and what can be done about it.
pub fn about(files: &Explorer, folder: &Folder, small: &Thumbnails, cx: &ViewCx) -> Vec<View> {
    let chosen = folder.chosen();
    let mut lines = Vec::new();
    // It says the same as the row, so it is no second thing by that name.
    let heading = |words: String| paragraph(words).text(Type::Strong).role(Role::None);
    match chosen.as_slice() {
        [] if matches!(folder.reading, Reading::Failed(_)) => return lines,
        [] if folder.count() == 0 || files.about_system(&folder.path).is_some() => {}
        [] => {
            lines.push(paragraph("Select an item to see more about it."));
            lines.push(gap(16.0));
        }
        [one] => {
            let now = Now(cx.now().clone());
            let row = files.row(folder, one, &now);
            lines.push(heading(row.name));
            let kind = one.kind.words();
            let much = if row.folder { row.items } else { row.size };
            lines.push(paragraph(match (row.broken, much.is_empty()) {
                (true, _) => "Link to something that isn't there".into(),
                (_, true) => kind.to_string(),
                _ => format!("{kind}, {much}"),
            }));
            let changed = now.whole_in_sentence(one.changed);
            lines.push(paragraph(format!("Changed {changed}")));
            lines.push(gap(16.0));
        }
        several => {
            lines.push(heading(crate::words::items(several.len() as u64)));
            let bytes: u64 = several.iter().filter(|e| !e.folder).map(|e| e.size).sum();
            if several.iter().all(|entry| !entry.folder) {
                lines.push(paragraph(crate::words::size(bytes)));
            }
            lines.push(gap(16.0));
        }
    }
    // Of several, the first picture there is.
    let shown = chosen.iter().find(|entry| entry.kind == Kind::Image);
    if let Some(picture) = shown.and_then(|one| small_of(small, folder, one, one.kind, PREVIEW, cx))
    {
        let logical = |px: u32| px as f32 / cx.scale();
        let (width, height) = (logical(picture.width), logical(picture.height));
        let picture = image(picture, Fit::Whole).size(width, height).rigid();
        lines.push(picture.id("explorer.preview").name("Preview"));
        lines.push(gap(16.0));
    }
    if chosen.is_empty()
        && let Some(words) = files.about_system(&folder.path)
    {
        lines.extend(words.map(|words| paragraph(words).margins(0.0, 0.0, 8.0, 0.0)));
        lines.push(link("explorer.to.~", "Go to Home"));
        return lines;
    }
    let kept = files.persistence(folder);
    let summary = match kept.waits.is_empty() {
        true => kept.words.clone(),
        false => "Waiting for the following processes to close their files:".into(),
    };
    let words = paragraph(summary)
        .id("explorer.persistence")
        .value(kept.value)
        .profile_key("keep.folders");
    let waiting = !kept.waits.is_empty();
    if waiting {
        // The bar comes first, and the sentence and the rows follow it.
    } else if !kept.temporary {
        lines.push(words.clone());
    } else {
        lines.push(row([clock(), words.clone().grow()]).align(Align::Start));
        lines.push(link("explorer.pane.keep", "Keep after restart").margins(7.0, 0.0, 0.0, 0.0));
    }
    if let Some(percent) = kept.percent {
        let bar = progress("explorer.keeping", "Copying", f64::from(percent) / 100.0);
        lines.push(bar.margins(7.0, 8.0, 0.0, 0.0));
        if waiting {
            lines.push(words.margins(7.0, 0.0, 0.0, 0.0));
        }
        for (at, row) in kept.waits.iter().enumerate() {
            let top = if at == 0 { 7.0 } else { 0.0 };
            lines.push(
                paragraph(row.clone())
                    .id("explorer.waits")
                    .margins(top, 0.0, 0.0, 0.0),
            );
        }
        if waiting {
            lines.push(gap(7.0));
        }
    }
    if let [one] = chosen.as_slice() {
        let repo = folder.state_of(&one.name).1;
        if repo.is_in() {
            let words = format!("{} in the repository.", repo.words());
            lines.push(paragraph(words).id("explorer.repository"));
        }
    }
    if folder.path.starts_with(files.home().path()) {
        let key = |image: &str, words: &str| {
            row([icon(image, cx.look().size.icon_small), text(words)])
                .align(Align::Center)
                .gap(4.0)
        };
        lines.push(gap(12.0));
        lines.push(heading("Repository".into()));
        lines.push(key("git", "Included").margins(4.0, 0.0, 3.0, 0.0));
        lines.push(key("lock", "Also encrypted"));
    }
    lines
}
