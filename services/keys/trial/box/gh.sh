# `gh` with a token in the Secret Service. With FROM=gh it is its own, as after `gh auth login`. Otherwise `secret-tool` has saved it, and `gh` has to ask.
printf ghp_madeup | /box/libsecret/bin/secret-tool store --label="Password for 'amber' on 'gh:github.com'" service gh:github.com username amber
mkdir -p ~/.config/gh
printf 'github.com:\n    users:\n        amber:\n    user: amber\n' > ~/.config/gh/hosts.yml
echo "$(/box/gh/bin/gh auth token) ($?)"
