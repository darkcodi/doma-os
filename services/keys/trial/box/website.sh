#!/bin/sh
# Answers one request: a cookie for whoever has none, and a note about who had one.
cookie=none
while IFS= read -r line; do
  line=${line%"$(printf '\r')"}
  [ -z "$line" ] && break
  case $line in
    [Cc]ookie:*) cookie=$line ;;
    "GET "*) asked=$line ;;
  esac
done
echo "$asked, $cookie" >> "/box/$NAME.website"
printf 'HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\nSet-Cookie: signed=in; Max-Age=900000; Path=/\r\n\r\n<title>x</title>hello'
