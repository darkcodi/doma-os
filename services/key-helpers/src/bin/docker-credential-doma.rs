//! `docker-credential-doma`, named as `doma` under `credHelpers` in the settings of Docker and Podman.

fn main() -> std::process::ExitCode {
    let (mut input, mut out) = (std::io::stdin(), std::io::stdout());
    doma_key_helpers::run(|words, vault| {
        doma_loose_keys::helpers::docker(words, &mut input, &mut out, vault)
    })
}
