//! Lets something happen in a made-up Doma Keys, for a test on a virtual screen: `doma-fake keys-wish lock`.

use super::Fake;
use crate::entry::NewEntry;
use crate::firefox::{Choice, Offer, Place, What};
use crate::one_password::Standing;
use crate::request::Inside;
use crate::status::{About, AddOn, Hint, State, Travel, Why};
use crate::{Core, Secret};
use doma_guard::Answer;

/// What can be wished for, for whoever wishes for something else.
pub const WISHES: &str = "\
  lock, open, damaged, other-password    What it says about itself
  no-words, together, waits              Whether another computer has the same
  found NAME                             Another computer was there first. The words are abandon (23 times) and art
  only-here REASON                       no-repository, not-private, nobody-knows, removed or may-not-send
  wants-in NAME                          Another computer asks to be let in
  answer ANSWER                          Of the owner to the next question: once, until, no or nobody
  hint WHAT                              still-at-host, took-a-place, not-confirmed, went-back, newer or old-passwords
  add-on STATE                           The add-on for Firefox: there, not-yet or off
  list                                   The list at a field of shop.example, at the pointer
  list-late                              The same while nothing fits and 1Password is asked. Rows come after 2 seconds
  save                                   The balloon after a sign-in at npmjs.com
  passkey WHAT                           The window for a passkey: use, make, has or unlock
  unanswered                             Claude Code wanted to push, and nobody was there
  1password STATE                        off, fetches, begins, code, password, first, same, same-by-app, looks, asks, asks-all,
                                         asks-new, holds, no-network, too-many, changed-more, another-account, empty, wrong, newer or
                                         app STATE: not-yet, not-installed, not-open, switched-off, waits-for-click, said-no, ran-out,
                                         silent, hung-up, no-such-account, in-a-room, stranger, not-understood
  add TITLE                              An entry comes from the other computer";

impl Fake {
    /// Does what these words say. `Err` is a sentence.
    pub fn wish(&self, words: &str) -> Result<(), String> {
        let (what, rest) = words.trim().split_once(' ').unwrap_or((words.trim(), ""));
        let odd = || format!("The made-up Doma Keys doesn't know \"{words}\". It knows:\n{WISHES}");
        match (what, rest) {
            ("lock", _) => self.lock(),
            ("unanswered", _) => {
                let said = "Claude Code in shop wanted to push to github.com.";
                if !self.has_no_answer(said) {
                    return Err("The part on the desktop isn't there yet.".into());
                }
            }
            ("open", _) => self.set_state(State::Open),
            ("damaged", _) => self.set_state(State::Damaged),
            ("other-password", _) => self.set_state(State::OtherPassword),
            ("no-words", _) => {
                self.set_travel(Travel::NoWords);
                self.hint(About::NoWords);
            }
            ("together", _) => self.set_travel(Travel::Together {
                last: None,
                waits: false,
            }),
            ("waits", _) => self.set_travel(Travel::Together {
                last: None,
                waits: true,
            }),
            ("found", name) if !name.is_empty() => {
                // On a line of its own: the world is held until its end.
                let now = self.world().now();
                self.finds(Inside {
                    by: name.into(),
                    at: Some(now - jiff::SignedDuration::from_hours(20)),
                    computers: vec![name.into(), "laptop".into()],
                    entries: 431,
                    is_vouched: true,
                    takes_a_place: false,
                });
            }
            ("add-on", state) => {
                let state = serde_json::from_value(state.into()).map_err(|_| odd())?;
                if state == AddOn::Unknown {
                    return Err(odd());
                }
                self.set_add_on(state);
                if state == AddOn::NotYet {
                    self.hint(About::NoAddOn);
                }
            }
            ("only-here", why) => {
                let why: Why = serde_json::from_value(why.into()).map_err(|_| odd())?;
                self.set_travel(Travel::OnlyHere { why });
                self.hint(About::OnlyHere(why));
            }
            ("wants-in", name) if !name.is_empty() => self.wants_in(name, "4821 0937 5512"),
            ("answer", answer) => match serde_json::from_value(answer.into()) {
                Ok(Answer::Other) | Err(_) => return Err(odd()),
                Ok(answer) => self.will_say(answer),
            },
            ("hint", "took-a-place") => self.hint(About::TookAPlace("pc".into())),
            ("hint", "still-at-host") => self.hint(About::StillAtHost("laptop".into())),
            ("hint", "not-confirmed") => self.hint(About::NotConfirmed),
            ("hint", "went-back") => self.hint(About::WentBack),
            ("hint", "newer") => self.hint(About::Newer(3)),
            ("hint", "old-passwords") => self.hint(About::OldPasswords),
            ("list", _) => self.offers(
                Place::Pointer,
                "shop.example",
                "",
                vec![
                    Choice::of(What::Login, "sam@example.org"),
                    Choice::of(What::Login, "sam-bot"),
                    Choice::of(What::Passkey, "sam"),
                    Choice::new(What::NewPassword),
                    Choice::new(What::Open),
                ],
            ),
            ("list-late", _) => {
                let looks = vec![Choice::new(What::Looks), Choice::new(What::NotNow)];
                let offer = Offer::new(Place::Pointer, 0, "shop.example", looks);
                let (keys, number) = (self.clone(), offer.number);
                self.shows(offer);
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let shared = Choice {
                        shared: "Family".into(),
                        ..Choice::of(What::Login, "everybody")
                    };
                    keys.add_rows(number, vec![Choice::of(What::Login, "sam-phone"), shared]);
                });
            }
            ("passkey", what) => {
                let what = match what {
                    "" | "use" => What::Passkey,
                    "make" => What::NewPasskey,
                    "has" => What::HasPasskey,
                    "unlock" => What::Unlock,
                    _ => return Err(odd()),
                };
                let mut choices = vec![Choice::of(what, "sam"), Choice::new(What::AnotherWay)];
                if what == What::Passkey {
                    choices.insert(1, Choice::of(what, "sam-bot"));
                }
                self.offers(Place::Window, "shop.example", "", choices)
            }
            ("save", _) => self.offers(
                Place::Balloon,
                "npmjs.com",
                "sam",
                vec![Choice::new(What::Save), Choice::new(What::NotForThisSite)],
            ),
            ("1password", state) => self.one_password_wish(state).ok_or_else(odd)?,
            ("add", title) if !title.is_empty() => {
                self.add(NewEntry::login(
                    title,
                    "https://new.example",
                    "sam",
                    Secret::new("made-up"),
                ));
            }
            _ => return Err(odd()),
        }
        Ok(())
    }

    fn hint(&self, about: About) {
        let mut world = self.world();
        world.hints.push(Hint { id: None, about });
        world.changed();
    }

    /// Nobody waits for the answer.
    fn offers(&self, place: Place, site: &str, user: &str, choices: Vec<Choice>) {
        let is_new = choices.iter().any(|one| one.what == What::NewPasskey);
        let has_phone = self.world().status.one_password != Standing::Off;
        self.shows(Offer {
            user: user.into(),
            isnt_on_phone: is_new && has_phone,
            ..Offer::new(place, 0, site, choices)
        });
    }

    fn shows(&self, offer: Offer) {
        let keys = self.clone();
        std::thread::spawn(move || {
            // On a virtual screen, the part on the desktop may still be on its way.
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !keys.has_desk() && std::time::Instant::now() < end {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            keys.offer(offer)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::asker;
    use crate::request::{Reply, Request};
    use crate::{Role, door};

    #[test]
    fn the_code_of_the_picture_comes_each_time() {
        let keys = Fake::with_content();
        let github = keys.rows().into_iter().find(|row| row.title == "GitHub");
        let id = github.unwrap().id;
        let digits = Request::Digits { id, copied: false };
        let Ok(Reply::Digits(digits)) = door::answer(&keys, &asker(Role::Window), digits) else {
            panic!("it has a code");
        };
        assert_eq!(digits.digits.reveal(), "492031");
        assert_eq!(digits.left, 18);
    }

    #[test]
    fn a_wish_changes_what_a_window_sees() {
        let keys = Fake::with_content();
        for (wish, state) in [
            ("lock", State::Locked),
            ("damaged", State::Damaged),
            ("open", State::Open),
        ] {
            keys.wish(wish).unwrap();
            assert_eq!(keys.status().state, state);
        }
        keys.wish("only-here not-private").unwrap();
        assert_eq!(
            keys.status().travel,
            Travel::OnlyHere {
                why: Why::NotPrivate
            }
        );
        keys.wish("wants-in laptop").unwrap();
        let computers = door::answer(&keys, &asker(Role::Window), Request::Computers);
        assert!(
            matches!(computers, Ok(Reply::Computers { asking, .. }) if asking[0].name == "laptop")
        );
        for odd in ["", "dance", "answer maybe", "found"] {
            assert!(keys.wish(odd).unwrap_err().contains("It knows"), "{odd}");
        }
    }
}
