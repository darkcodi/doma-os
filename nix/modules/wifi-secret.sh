# NetworkManager ignores the hidden file. Only the complete, protected connection gets its final name.
set -eu
temporary=$(mktemp "${3%/*}/.doma-wifi.XXXXXXXX")
trap 'rm -f "$temporary"' EXIT
cat "$2" > "$temporary"
mapfile -t lines
escape() {
  local value=$1
  [[ -n $value && $value != *$'\r'* ]] || return 1
  value=${value//\\/\\\\}
  value=${value//$'\t'/\\t}
  case $value in " "*) value="\\s${value# }" ;; esac
  printf '%s' "$value"
}
case $1 in
  account)
    [[ ${#lines[@]} == 3 && ${lines[0]} == peap-mschapv2 ]] || exit 1
    user=$(escape "${lines[1]}")
    password=$(escape "${lines[2]}")
    printf '\n[wifi-security]\nkey-mgmt=wpa-eap\nauth-alg=open\n\n[802-1x]\neap=peap;\nphase2-auth=mschapv2\nidentity=%s\npassword=%s\n' "$user" "$password"
    ;;
  password)
    [[ ${#lines[@]} == 1 ]] || exit 1
    password=$(escape "${lines[0]}")
    printf '\n[wifi-security]\nkey-mgmt=wpa-psk\npsk=%s\n' "$password"
    ;;
  *) exit 1 ;;
esac >> "$temporary"
mv -f "$temporary" "$3"
