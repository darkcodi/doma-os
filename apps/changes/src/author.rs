//! The same two fields in Your changes and Control Panel. A draft never goes into saved window state.

use doma_bus::types::GitAuthor;
use doma_toolkit::{
    Event, Look, Value, View, What, WindowSpec, button, column, dialog, form, line, paragraph,
    text, text_field,
};

pub const WINDOW: &str = "git.author";

#[derive(Debug)]
pub struct Editor {
    draft: GitAuthor,
    saving: bool,
    error: Option<String>,
}

pub enum Done {
    Cancel,
    Save(GitAuthor),
}

impl Editor {
    pub fn new(draft: GitAuthor) -> Self {
        Self {
            draft,
            saving: false,
            error: None,
        }
    }

    pub fn failed(&mut self, error: String) {
        self.saving = false;
        self.error = Some(error);
    }

    pub fn window(parent: &str, commit: bool) -> WindowSpec {
        let title = if commit {
            "Commit to your profile repository"
        } else {
            "Author of new commits"
        };
        WindowSpec::dialog(WINDOW, title, parent, Look::built_in().size.open.git_author).icon("git")
    }

    pub fn view(&self, commit: bool) -> View {
        let ready = !self.saving;
        let name = text_field("author.name", self.draft.name.as_str())
            .enabled(ready)
            .grow();
        let email = text_field("author.email", self.draft.email.as_str())
            .enabled(ready)
            .grow();
        let (name, email) = if self.draft.name.is_empty() || !commit {
            (name.first_focus(), email)
        } else {
            (name, email.first_focus())
        };
        let fields = form([line("Name", name), line("Email", email)]);
        let mut body = vec![
            text(if commit {
                "Who is making this commit?"
            } else {
                "Who will make new commits?"
            })
            .strong(),
            paragraph(
                "Git records your name and email with each commit. Anyone who can read the repository can see both.",
            ),
            fields,
            paragraph("You can use the noreply address GitHub gives you.").soft(),
            paragraph("Doma saves these details only for this profile repository."),
        ];
        if let Some(error) = &self.error {
            body.push(paragraph(error.as_str()).ink(doma_toolkit::Paint::Warn));
        }
        dialog(
            "git",
            [column(body).gap(Look::built_in().size.changes.gap)],
            [
                button("author.cancel", "Cancel").enabled(ready).on_escape(),
                button(
                    "author.save",
                    if commit { "Save and commit" } else { "Save" },
                )
                .enabled(ready && !self.draft.missing())
                .on_return(),
            ],
        )
    }

    pub fn event(&mut self, event: &Event) -> Option<Done> {
        if self.saving {
            return None;
        }
        match (event.id.as_str(), &event.what) {
            ("author.name", What::Change(Value::Text(value))) => self.draft.name = value.clone(),
            ("author.email", What::Change(Value::Text(value))) => self.draft.email = value.clone(),
            (_, What::Cancel | What::Close) | ("author.cancel", What::Activate) => {
                return Some(Done::Cancel);
            }
            ("author.save", What::Activate) | (_, What::Submit) => {
                if let Some(error) = self.draft.problem() {
                    self.error = Some(error.into());
                    return None;
                }
                self.saving = true;
                return Some(Done::Save(self.draft.clone()));
            }
            _ => return None,
        }
        self.error = None;
        None
    }
}
