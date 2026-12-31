//! `git-credential-doma`, named as `helper = doma` in Git's settings for a server.

fn main() -> std::process::ExitCode {
    let (mut input, mut out) = (std::io::stdin(), std::io::stdout());
    doma_key_helpers::run(|words, vault| {
        doma_loose_keys::helpers::git(words, &mut input, &mut out, vault)
    })
}
