# Keys for Debian packages

Only the public keys, in the form that gpgv reads. Every list is checked against its own keyring.

- `debian.gpg` has [Debian's keys](https://ftp-master.debian.org/keys.html) from `archive-key-12.asc`, `archive-key-13.asc` and `release-13.asc`. Debian signs trixie with all three.
- `security.gpg` has the keys for Debian Security from `archive-key-12-security.asc` and `archive-key-13-security.asc` at the same address.
- `extrepo.gpg` has [extrepo's key](https://salsa.debian.org/extrepo-team/extrepo/-/blob/master/keyring.asc) from `keyring.asc` in [extrepo 0.15](https://deb.debian.org/debian/pool/main/e/extrepo/extrepo_0.15.tar.xz), fingerprint `7A85 02E9 FF47 65B1 62A9 6417 1283 BEE9 04FB 0E04`. It signs the directory. Each publisher has its own key, whose SHA-256 is in that directory.
