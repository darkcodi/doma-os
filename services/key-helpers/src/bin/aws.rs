//! `doma-aws-key PROFILE`, named as `credential_process` in `~/.aws/config`.

fn main() -> std::process::ExitCode {
    doma_key_helpers::run(|words, vault| {
        doma_loose_keys::helpers::aws(words, &mut std::io::stdout(), vault)
    })
}
