# secret-tool saves something, a copy of it under another name wants to have it, and it goes again.
tool=/box/libsecret/bin/secret-tool
printf sesame | $tool store --label="My mail" account mail
echo "$($tool lookup account mail) (its own: $?)"
cp $tool /tmp/other
echo "$(/tmp/other lookup account mail) (another program: $?)"
$tool search --all account mail
$tool clear account mail
$tool lookup account mail
echo "(gone: $?)"
