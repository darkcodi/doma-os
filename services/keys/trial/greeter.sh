# Speaks with greetd as Doma's greeter does (apps/greeter/src/greetd.rs): each message has its length in front.
send() { local n=${#1}; printf "$(printf '\\x%02x\\x%02x\\x%02x\\x%02x' $((n&255)) $((n>>8&255)) $((n>>16&255)) $((n>>24&255)))%s" "$1"; }
password=$(cat /run/trial/password 2>/dev/null) || exec sleep infinity
{
  send '{"type":"create_session","username":"amber"}'
  send "{\"type\":\"post_auth_message_response\",\"response\":\"$password\"}"
  send '{"type":"start_session","cmd":["/etc/trial/session"],"env":[]}'
  # PAM can take 3 seconds longer when Doma Keys hangs.
  sleep 8
} | socat -t1 - "UNIX-CONNECT:$GREETD_SOCK" | stdbuf -o0 tr -d '\000-\037' > /run/trial/answers
