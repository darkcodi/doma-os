//! What is different on every computer: its name, and the first of its keyboard layouts.

use std::path::Path;

use resvg::usvg::roxmltree::{Document, Node, ParsingOptions};

use crate::assets::Assets;
use crate::pen::{PLAIN, Pen, Style};
use crate::{Everywhere, Result};

/// The name of a keyboard, and the short one that is on the sign for it.
#[derive(Debug, PartialEq, Eq)]
pub struct Keyboard {
    pub name: String,
    pub short: String,
}

impl Keyboard {
    /// `rules` is the folder with base.xml of xkeyboard-config, which has a name for each layout and each of its variants.
    pub fn find(layout: &str, variant: &str, rules: &Path) -> Result<Keyboard> {
        let text = std::fs::read_to_string(rules.join("base.xml"))?;
        let options = ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let list = Document::parse_with_options(&text, options)?;
        let item = |node: Node<'_, '_>, wanted: &str| {
            let item = child(node, "configItem")?;
            (child(item, "name")?.text()? == wanted).then_some(item.id())
        };
        let nodes = |kind| {
            list.descendants()
                .filter(move |node| node.has_tag_name(kind))
        };
        let mut items = Vec::new();
        if let Some((node, found)) =
            nodes("layout").find_map(|node| Some((node, item(node, layout)?)))
        {
            let mut variants = node
                .descendants()
                .filter(|node| node.has_tag_name("variant"));
            items.extend(variants.find_map(|node| item(node, variant)));
            items.push(found);
        }
        // What the variant doesn't say is that of its layout.
        let said = |tag| {
            let mut items = items.iter().filter_map(|item| list.get_node(*item));
            items.find_map(|item| Some(child(item, tag)?.text()?.to_owned()))
        };
        Ok(Keyboard {
            name: said("description")
                .unwrap_or_else(|| format!("{layout} {variant}").trim().into()),
            short: said("shortDescription").unwrap_or_else(|| layout.chars().take(2).collect()),
        })
    }

    fn sign(&self) -> String {
        self.short
            .chars()
            .take(3)
            .collect::<String>()
            .to_uppercase()
    }
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|child| child.has_tag_name(name))
}

pub fn draw(assets: &Path, out: &Path, computer: &str, keyboard: &Keyboard) -> Result {
    let assets = &Assets::read(assets)?;
    let everywhere = Everywhere::new(assets, out);
    let (light, ink) = (assets.color("light"), assets.color("ink"));
    everywhere.draw("keyboard", (364, 18), |pen: &mut Pen| {
        let (sign, small) = (
            keyboard.sign(),
            Style {
                size: 11,
                bold: false,
            },
        );
        pen.fill([0, 0, 20, 16], assets.color("title-from"));
        let wide = assets.letters(false).wide(&sign, small.size);
        pen.text((21 - wide).div_euclid(2), 11, &sign, light, small);
        pen.text(27, 12, &keyboard.name, ink, PLAIN);
    })?;
    everywhere.line("computer", 288, computer, ink, PLAIN)
}
