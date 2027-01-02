# The design

This is how Doma looks, in the spirit of an office PC of the year 2000. The owner [approved it](../docs/DECISIONS.md#the-product) on 26 December 2026, by a picture of the desktop that clicked. Since Doma looks like that itself, its own windows are the picture.

The colors, edges, sizes, icons and fonts that Doma's programs use are in [`crates/look`](../crates/look), and nowhere else. A change to the look starts with real pictures of Doma to choose from, and the owner chooses. `tests/run-screen.sh` and `doma screen capture` take them, see [Testing](../docs/TESTING.md#virtual-screens).

![Explorer on the desktop, with the taskbar below](desktop.png)

![The Start menu](menu.png)

![Control Panel with five groups of large icons](control-panel.png)

![Two pages in windows of their own in an earlier version](pages.png)

These are the windows for app permissions that the owner chose. [App isolation](../docs/APP_ISOLATION.md#the-windows) says what each does, and which others were [built after the closest one](../docs/APP_ISOLATION.md#windows-without-an-approved-picture).

![The windows for app permissions](app-permissions.png)

Below are the rules.

## Colors
face #D4D0C8, white #FFFFFF, shadow #808080, dark #404040, text #000000, off text #808080 with a white copy one pixel to the lower right, window ground #FFFFFF, selection #0A246A with white text, front title #0A246A to #A6CAF0 from left to right with white bold text, idle title #808080 to #C0C0C0 with text #D4D0C8, desktop #3A6EA5 where no wallpaper is, tooltips and balloons #FFFFE1 with a black line, links #0033CC underlined. A checker of single pixels, face and white, fills the track of scroll bars and pressed buttons in the bar.
Doma's own colors appear only in its logo (three houses: blue, yellow, red) and in icons.

## Edges, always exactly like this (outer line, then inner line; "tl" is top and left, "br" is bottom and right)
- Window and menu: tl #D4D0C8 then #FFFFFF; br #404040 then #808080. A window has 2 more pixels of face inside.
- Button: tl #FFFFFF; br #404040 then #808080. Pressed: a single line #808080 all around and the content one pixel lower and further right. The default button has a black line around it. Focus is a dotted black line 3 px inside.
- Field, list, sunken content: tl #808080 then #404040; br #FFFFFF then #D4D0C8.
- Tray, panels of a status bar: one line, tl #808080, br #FFFFFF.
- Group box and separators: a line #808080 with a line #FFFFFF below and to the right.
- Flat tool buttons: no edge. Under the pointer: tl #FFFFFF, br #808080. Pressed: tl #808080, br #FFFFFF.
- No rounded corners, no soft shadows, no blur, no transparency. Only menus and balloons may have the plain shadow of that time, or none.

## Type
Tahoma and Tahoma Bold from [`crates/look/assets/fonts`](../crates/look/assets/fonts), 12 px everywhere, bold only for front titles, headings in the side pane, the default command of a menu and the Start button. Nothing smaller than 11 px. Text sits on whole pixels, and icons and text of a row share one middle line.

## Sizes in pixels
Frame 4, title bar 19, title buttons 16 x 14 (minimize and maximize touch, close has 2 px before it, 2 px to the edge), menu bar 20, tool bar 26 with icons of 16 (text beside some), address row 24, status bar 20, scroll bars 16, list header 19, list rows 18, push buttons 75 x 23 at least, fields 21, check boxes 13, round choices 12, tabs 20 (the front one 2 higher and wider), menu rows 19, separators 9. The bar at the bottom: 40 in all, with a white line below its top edge, buttons 34 high.

## Shell
- **Bar**: 40 high, so 60 pixels at a scale of 150%. Start button (logo 24, bold "Start"), an etched line and grip, three or four small launch icons, line and grip, the window buttons (all as wide as 180 at most, icon of 24, text cut with dots; the front one pressed, checkered, bold), and at the right the tray. All buttons have the same distance of 3 px.
- **The lower right corner** is nothing but the tray, one sunken panel: icons of 16 at an even distance of 24 from middle to middle, in one style and of the same visual weight, then the time "14:05" with the date "24 Dec" below it. All on one middle line, equal gaps at both ends, 2 px to the edge of the screen. "2 changes" (uncommitted changes of the setup) is one more icon there: a page with a pencil and a small number, and it can speak in a balloon.
- **[The bell, Telegram’s paper plane](../docs/DESIGN.md#the-taskbar) and [the hammer](../docs/DESIGN.md#build-monitor)** are the same height as the other signs and level with them. Each badge overlaps the lower right corner and grows to the right to fit every digit. The badge is grey for **0** and red for higher numbers, except when Telegram shows that all unread messages are in muted chats. Then its badge uses the same grey as **0**. The bell is silver at zero and gold otherwise. The hammer’s wooden handle stays in color.
- **[Tray Icons](../docs/DESIGN.md#tray-icons)** has a scrolling list with two columns. **Icon** shows the picture and name. Under **Where to show it**, each row has a choice of **In the tray**, **Behind the arrow** or **Hidden**. Below are **Restore Defaults**, **OK** and **Cancel**. The up arrow at the left of the tray opens a small panel above it with the same icons and badges. The arrow goes away when the panel is empty.
- **[Balloon](../docs/DESIGN.md#the-taskbar)**, pale yellow with a small tail pointing to the tray. An app’s name and its icon when known have a line of their own above the bold title and the message. A contact’s picture goes beside the contact’s name.
- **Start menu**: a band at the left from black at the top to blue (22 px, "Doma OS" bold and white, reading upwards, with the version thinner), rows of 32 with icons of 24 or 32: Software, Doma Update, then Programs, Documents, Control Panel, Search, System Properties, then Lock, Shut down. Submenus with rows of 20 and icons of 16, first the folders (a folder with a small window before it), then the apps.
- **Windows**: icon, bold title, three title buttons. Maximize, restore and close stand in the middle of their button, and minimize is 4 px from its left and 6 from its right. Lines that go across or down are whole pixels at every scale, and slanted ones are smooth from 125% on. A button that is off has the same sign in the color of off text, without the white copy that words have. Every window stands alone. There are no stacks, groups or shared title bars.
- **Third-party apps** keep their inside. The exception is Firefox, because a browser is open all day: it looks as if it had been made for this desktop. Menu bar, tabs like those of a property sheet, tools with our icons, a sunken address field, beveled menus with a navy row, its settings in grey. A private window has a purple strip like a second title bar, with its menus, a mask and the words "Private browsing", and what is selected in it is purple. Web pages stay as they are. Its icon is the fox around the globe that people know from its first years, drawn by ourselves; the plain globe stands for any other browser.

## Explorer, Doma's app for files
It works in one window: Back, Forward, Up, menu bar File, Edit, View, Tools, Help, tool bar, address row with Go, side pane or folder tree, thumbnails, large icons, small icons, list, details, status bar, double-click opens, F2 renames in place, the title is the name of the folder. **Doma's additions sit where that system had something of the same kind, so that they feel as if they had always been there:**
- **Keep after restart** is what "Make available offline" was: an entry with a tick in the right-click menu and in File, a small badge on the icon for the exception, a line in the side pane. A tick means it is kept. No zones, no shading, no ghost icons, no sign on ordinary items.
- **Encrypted** is what the encryption attribute was: a check box in Properties under Attributes, and in the right-click menu an entry with a tick. A lock stands above the Git sign beside a large icon. The name keeps its usual color.
- **Include in repository** is what Sharing was: an entry with a tick, a check box in Properties, "Included" in the column. The Git sign stands beside the lower right corner of each included icon, even when encrypted. The side pane explains both signs.
- **Earlier versions** has a tab of its own in Properties, with a list of versions (date, message of the commit, computer) and the buttons View, Copy..., Restore.
- **Properties** is a property sheet with the tabs General and Earlier versions. General: icon of 32 and a field with the name, a line, Type, Location, Size, Contains, a line, Changed, a line, then "Attributes:" with the check boxes "Keep after restart", "Include in repository" and "Encrypt contents", each with a short grey line below that says what it does ("Without this, it is erased when the computer restarts." and so on), and OK, Cancel, Apply at the bottom right.
- **What is kept is normal and has no mark. What is temporary has a small badge on its icon** at the lower left, as shortcuts had their arrow: a white 11 px clock with a dark line (7 px on small icons). Temporary and kept items stand in one list in one order.
- **A link has the arrow that shortcuts had**, in that corner: a white square of 11 px with a black line and a black arrow (8 px on small icons). If the link is temporary, the clock keeps the corner, because all clocks stand in one column, and the arrow is at the lower right.
- **Side pane** (large icons and details alike, about 176 px, white, its top fading from a very pale blue): the folder's icon of 32 and its name in 18 px bold, a fine navy line that fades out to the right, then text about the selection. Nothing selected: "Select an item to see more about it." and "13 items, 4 of them temporary." With a selection: name in bold, "Folder, 7 items", "Changed today 13:58", a blank line, the clock badge with "Temporary. It will be erased at the next restart." and the link "Keep after restart". At the bottom "See also" with links: Downloads, Projects, Trash.
- **Large icons** of 32 in cells of about 92 x 74, label below in one or two lines, centered. Selected: the icon tinted navy, the label white on navy with a dotted line.
- **Thumbnails**: pictures of 96 at most in frames of 106 with a line of #D4D0C8, in cells of 124 x 148, label below as in large icons. Other files and folders have their icon at 64 in the same frame. Selected: two lines of navy instead of the grey one, and the label white on navy.
- **Details**: columns Name, Size, Type, Changed, After restart, Repository. "After restart" says "Kept" in #808080 or "Erased" in black. A click on its header sorts by it, and that is all the grouping there is. "Repository" says "Included" or "Encrypted" or nothing.
- **Folders** (a tree instead of the side pane): a small header "Folders" with an x, dotted lines, plus and minus boxes.
- Tool bar: Back, Forward, Up, line, Search, Folders, line, Copy, Move, Delete, Undo, line, Views. Text only beside Back, Search and Folders. Colorful when usable, grey and embossed when not. Address row: "Address", a field with icon and place, a drop button, "Go".
- Status bar: "13 items (4 temporary)", free space, and a small icon with "This computer".

## Control Panel
Control Panel has the same bars, side pane and status bar as Explorer.
- **Classic View** opens with large icons under five headings in small bold letters. Each group starts a new row. The icons wrap as the window narrows and the whole list scrolls together.
- **Small icons**, **List** and **Details** show the items by name. Changing the view keeps the selection.
- **The window of a page** is a property sheet: only the button to close in its title, tabs, the page on the raised sheet, and "Close" at the lower right. At a scale of 200% it is never higher than 473, so that it fits on 1920 × 1080.

## Icons: one hand
Seen from the front, turned a little to the left where that helps, light from the upper left. A fine outline of one pixel: a dark tone of the object's own color at the top and left, black or nearly black at the bottom and right. Fills in two to four tones or a short soft gradient, a white glint along the lit edges. Palette: folder yellow #FFF3B0 #FFDC73 #E8B13C #9C6E12; paper white, #E3ECF7, lines #7F93B5; beige machines #F2EFE6 #D8D3C4 #A39D8B; screens #0A246A to #5AA0E8; blue #2F62B8, green #3E9B46, red #C8372D, gold #F0B429, steel #8FA3B8. Crisp on the pixel grid: horizontal and vertical lines on whole pixels (shape-rendering="crispEdges" where it helps), slants drawn as clean steps or smooth shapes, never blurred. No thick cartoon outline, no isometric boxes, no flat modern glyphs, no emoji.
Each icon is an SVG with viewBox "0 0 32 32" or "0 0 16 16". The small ones are drawn for their size, with less in them, and never just made smaller.
They are all in [`crates/look/assets/icons`](../crates/look/assets/icons).
The Doma logo stays as it is, small without windows.
