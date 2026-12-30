echo "== oo7's own library, as Mail uses it"; printf token | /nix/store/w9ymvnc0b1pnkp2zqw669rham2bq2cm0-oo7-0.7.1/bin/oo7-cli store "Mail for amber" application=doma-mail account=amber 2>&1 | tail -2; /nix/store/w9ymvnc0b1pnkp2zqw669rham2bq2cm0-oo7-0.7.1/bin/oo7-cli search application=doma-mail 2>&1 | head -8; /nix/store/w9ymvnc0b1pnkp2zqw669rham2bq2cm0-oo7-0.7.1/bin/oo7-cli lookup application=doma-mail 2>&1 | head -6
echo "== gh"; printf ghp_madeup | /try/app-libsecret.out/bin/secret-tool store --label="gh" service gh:github.com username amber
mkdir -p ~/.config/gh; printf 'github.com:\n    git_protocol: https\n    users:\n        amber:\n    user: amber\n' > ~/.config/gh/hosts.yml
/try/app-gh/bin/gh auth token; echo "($?)"
echo "== seahorse"; timeout 8 /try/app-seahorse/bin/seahorse 2>&1 | tail -3
echo "== the same again, by hand"; busctl --user call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service ReadAlias s default; busctl --user tree org.freedesktop.secrets --list | grep -c login/
