# NotepadEX: runs the commands of one connection side by side.
# In:  run ID LINES SIZE, the command (LINES lines), SIZE bytes for its input
#      ping ID
#      watch ID COUNT, a folder a line; unwatch ID
# Out: done ID STATUS SIZE SIZE, the output, the error output
#      pong ID
#      news ID SIZE, a line each: d or f, and the folder or file that changed
d=$(mktemp -d "${TMPDIR:-/tmp}/notepadex.XXXXXX") && mkfifo "$d/q" && exec 3<>"$d/q" || {
  echo "NEX-HELPER none"
  [ -z "$d" ] || rm -rf "$d"
  exit 1
}
trap 'echo end >&3; rm -rf "$d"' EXIT
trap 'exit 1' HUP INT TERM
# takes SIZE bytes of the input and none of those after them
if [ "$(printf abcdef | { head -c 3 >/dev/null; cat; } 2>/dev/null)" = def ]; then
  take() { head -c "$1"; }
elif [ "$(printf abcdef | { dd bs=3 count=1 iflag=fullblock >/dev/null; cat; } 2>/dev/null)" = def ]; then
  take() { dd bs="$1" count=1 iflag=fullblock 2>/dev/null; }
else
  take() { dd bs=1 count="$1" 2>/dev/null; }
fi
size() { echo $(($(wc -c <"$1"))); }
# all that is said goes through here, one after the other
while read -r what id s <&3; do
  case $what in
  end) break ;;
  pong) echo "pong $id" ;;
  done)
    echo "done $id $s $(size "$d/$id.out") $(size "$d/$id.err")"
    cat "$d/$id.out" "$d/$id.err"
    rm -f "$d/$id.in" "$d/$id.out" "$d/$id.err"
    ;;
  news)
    echo "news $id $(size "$d/$id.news")"
    cat "$d/$id.news"
    rm -f "$d/$id.news"
    ;;
  esac
done &
# The folders listed in $1.dirs are looked through again and again, more
# seldom the more is in them, for what is newer than the last time.
look() {
  while IFS= read -r r; do
    find "$r" -xdev \( -name node_modules -o -path '*/.git/objects' -o -path "$d" \) -prune -o "$@" 2>/dev/null
  done <"$w.dirs"
}
# (one -exec for both kinds: with two, the find of BusyBox runs neither)
kinds='for f; do
  if [ -d "$f" ] && [ ! -L "$f" ]; then printf "d%s\n" "$f"; else printf "f%s\n" "$f"; fi
done'
# The find of BusyBox does not look at parts of a second: what changes in the
# second of a look, but after it, is found by the next look.
stamp() { : >"$1"; }
if find --help 2>&1 | grep -q BusyBox; then
  stamp() { : >"$1" && touch -d "@$(($(date +%s) - 1))" "$1"; }
fi
watch() {
  w=$d/$1
  stamp "$w.old"
  n=$(look -print | wc -l)
  t=0
  while sleep $((2 + n / 20000 + t * 20)) && [ -f "$w.dirs" ]; do
    [ -f "$w.news" ] && continue
    stamp "$w.new"
    t=$(date +%s)
    look -newer "$w.old" -exec sh -c "$kinds" sh {} + | head -n 2000 >"$w.found"
    t=$(($(date +%s) - t))
    mv -f "$w.new" "$w.old"
    if [ -s "$w.found" ]; then
      mv -f "$w.found" "$w.news"
      echo "news $1" >&3
    fi
  done
  rm -f "$w".*
}
nl='
'
echo "NEX-HELPER ready"
while read -r what id lines bytes; do
  case $what in
  ping) echo "pong $id" >&3 ;;
  unwatch) rm -f "$d/$id.dirs" ;;
  run | watch)
    text=
    while [ "$lines" -gt 0 ]; do
      IFS= read -r line || exit 1
      text=$text$line$nl
      lines=$((lines - 1))
    done
    if [ "$what" = watch ]; then
      printf %s "$text" >"$d/$id.dirs"
      watch "$id" </dev/null >/dev/null 2>&1 &
      continue
    fi
    in=/dev/null
    if [ "${bytes:-0}" -gt 0 ]; then
      in=$d/$id.in
      take "$bytes" >"$in"
      # the connection broke, or the disk is full: not run with half of it
      [ "$(size "$in")" = "$bytes" ] || exit 1
    fi
    {
      "${SHELL:-/bin/sh}" -c "$text" <"$in" >"$d/$id.out" 2>"$d/$id.err" 3>&-
      echo "done $id $?" >&3
    } &
    ;;
  esac
done
