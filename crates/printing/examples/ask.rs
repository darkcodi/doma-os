//! Asks a print service: `cargo run -p doma-printing --example ask -- SOCKET look|find|add ADDRESS NAME|follow|pause ID|…`.
use doma_printing::{Act, Changes, Cups};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let cups = Cups::at(&words[0]);
    let word = |at: usize| words.get(at).cloned().unwrap_or_default();
    let number = word(2).parse().unwrap_or(0);
    let act = match word(1).as_str() {
        "find" => {
            let found = cups.find(5, |found| println!("so far: {}", found.len()));
            return println!("{:#?}", found.await);
        }
        "add" => return println!("{:?}", cups.add(&word(2), &word(3), "").await),
        "subscribe" => return println!("{:?}", cups.subscribe().await),
        "document" => return println!("{:?}", cups.document(number).await),
        "follow" => {
            let begin = std::time::Instant::now();
            let mut changes = Changes::of(&cups).await.unwrap();
            while changes.next(true).await {
                println!("changed after {:?}", begin.elapsed());
            }
            return;
        }
        "pause" => Act::Pause(word(2)),
        "go-on" => Act::GoOn(word(2)),
        "cancel-all" => Act::CancelAll(word(2)),
        "remove" => Act::Remove(word(2)),
        "default" => Act::MakeDefault(word(2)),
        "test" => Act::TestPage(word(2)),
        "hold" => Act::Hold(number),
        "release" => Act::Release(number),
        "again" => Act::StartAgain(number),
        "cancel" => Act::Cancel(number),
        "describe" => Act::Describe {
            id: word(2),
            name: word(3),
            place: word(4),
        },
        _ => return println!("{:#?}", cups.look().await),
    };
    println!("{:?}", cups.act(&act).await);
}
