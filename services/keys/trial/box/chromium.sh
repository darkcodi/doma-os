# chromium.sh START...: starts Chromium so many times, and says each time whether it still has a cookie of the website and what is on the disk. A
# start whose name ends with `long` takes 40 seconds, because Chromium writes cookies every 30.
systemd-socket-activate -E NAME --inetd -a -l 127.0.0.1:8000 /try/website.sh > /dev/null 2>&1 &
for start; do
  : > "/box/$NAME.website"
  case $start in *long) long=40 ;; *) long=12 ;; esac
  timeout $long /box/chromium/bin/chromium --no-sandbox --no-first-run --ozone-platform=x11 --disable-gpu --user-data-dir=/home/amber/chromium \
    "http://127.0.0.1:8000/$start" > "/box/$NAME.$start" 2>&1
  # Of what is there before it hears of a new one.
  echo "$start: $(grep "/$start" "/box/$NAME.website")"
  echo "  on the disk: $(tr -c '[:print:]' '\n' < /home/amber/chromium/Default/Cookies | grep -a 127.0.0.1 | cut -c1-20 | tr '\n' ' ')"
done
