/// What a key is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    GitHub,
    GitLab,
    Npm,
    CratesIo,
    PyPi,
    Docker,
    Aws,
    Google,
    Azure,
    Hetzner,
    Cloudflare,
    Slack,
    Stripe,
    OpenAi,
    Anthropic,
    /// A private key for SSH.
    Ssh,
    /// A private key of age.
    Age,
    /// Any other private key.
    PrivateKey,
    /// What signs for a Nix cache.
    Nix,
    Password,
    Token,
    Secret,
    /// The whole name, such as `Shopify token`.
    Other(&'static str),
}

impl Kind {
    /// In a sentence without an article, such as `GitHub token`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::GitHub => "GitHub token",
            Kind::GitLab => "GitLab token",
            Kind::Npm => "npm token",
            Kind::CratesIo => "Cargo token",
            Kind::PyPi => "PyPI token",
            Kind::Docker => "Docker password",
            Kind::Aws => "AWS key",
            Kind::Google => "Google key",
            Kind::Azure => "Azure key",
            Kind::Hetzner => "Hetzner token",
            Kind::Cloudflare => "Cloudflare token",
            Kind::Slack => "Slack token",
            Kind::Stripe => "Stripe key",
            Kind::OpenAi => "OpenAI key",
            Kind::Anthropic => "Anthropic key",
            Kind::Ssh => "SSH key",
            Kind::Age => "age key",
            Kind::PrivateKey => "private key",
            Kind::Nix => "Nix signing key",
            Kind::Password => "password",
            Kind::Token => "token",
            Kind::Secret => "secret",
            Kind::Other(name) => name,
        }
    }

    /// `a GitHub token`, `an AWS key`.
    pub fn with_article(self) -> String {
        let name = self.name();
        // By sound: SSH, npm and xAI are spelled out.
        let an = name.to_lowercase().starts_with(['a', 'e', 'i', 'o'])
            || ["SSH", "npm", "xAI"]
                .iter()
                .any(|word| name.starts_with(word));
        format!("{} {name}", if an { "an" } else { "a" })
    }

    /// For files, so that a new version reads what an old one has written. It never changes.
    pub fn id(self) -> String {
        self.name().to_lowercase().replace([' ', '.'], "-")
    }
}
