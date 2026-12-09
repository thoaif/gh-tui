# A plugin for tests/ui.rs. `show` marks #101 and #102. `poke` keeps the request it was
# sent as its data about #101, and says so. `choose` asks to pick a workspace: two at
# once, and more from the loads `lab`, which answers, and `farm`, which fails. `chosen`
# keeps the request that comes back, as `poke` does.
case "$1" in
show)
  cat >/dev/null
  printf '%s' '{"show": {
    "101": {"mark": "»", "color": "yellow", "line": "Tab 3 · agent working"},
    "102": {"mark": "!", "color": "red", "line": "Waiting on you"}}}'
  ;;
poke | chosen)
  printf '{"message": "Done: %s", "tone": "good", "data": {"101": ' "$1"
  cat
  printf '}}'
  ;;
choose)
  cat >/dev/null
  printf '%s' '{"pick": {"title": "Workspace for #101", "action": "chosen",
    "items": [
      {"label": "ground", "detail": "local", "value": {"workspace": "w1"}},
      {"label": "rocket", "detail": "local", "value": {"workspace": "w2"}}],
    "load": [
      {"label": "lab", "action": "workspaces", "value": "lab"},
      {"label": "farm", "action": "workspaces", "value": "farm"}]}}'
  ;;
workspaces)
  case "$(cat)" in
  *'"load":"farm"'*)
    echo "no answer" >&2
    exit 1
    ;;
  esac
  # Slow enough for a test to see the picker before lab's items come.
  sleep 0.3
  printf '%s' '{"items": [
    {"label": "rocket", "detail": "lab", "value": {"machine": "lab", "workspace": "w2"}},
    {"label": "thrust-vector-tuning", "detail": "lab", "value": {"machine": "lab", "workspace": "w3"}}]}'
  ;;
*)
  echo "no action $1" >&2
  exit 2
  ;;
esac
