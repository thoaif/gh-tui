# Herdr can leave an agent_session on a pane after the agent has exited.
def live_session:
  .agent_session as $s
  | select(.agent != null and .agent == $s.agent and $s.kind == "id")
  | select($s.value | type == "string" and length > 0)
  | {agent: .agent, id: $s.value};

def identity: {machine, target, agent, id};

# Only the agent's own checkout can vouch for it, even in a tab with several panes.
def discovered($state; $named):
  $named | to_entries[] | .key as $number | .value[] as $tab
  | $state[$tab.machine] as $host
  | $host.panes[] | select(.tab_id == $tab.tab)
  | (.foreground_cwd // .cwd) as $cwd
  | select($cwd | IN($tab.folders[]))
  | live_session + {number: ($number | tonumber), machine: $tab.machine,
                    machine_label: $host.label, target: $host.target, cwd: $cwd,
                    label: $tab.label, at: (now | floor)};

# Links between issues and PRs can change. Join their histories when reading them.
def conversations($history):
  [.number, (.closes // .closed_by // [])[]] as $numbers
  | [$numbers[] | $history[tostring][]?]
  | group_by(identity) | map(max_by(.at)) | sort_by(-.at);

def by_number:
  group_by(.number) | map({key: (.[0].number | tostring), value: .}) | from_entries;

def title:
  "\(.agent) \(.id[-8:]) · \(.label[:80])";

def rows_for($history; $state):
  conversations($history) as $all
  | [$all[:3][]
     | . as $session
     | $state[.machine] as $host
     | (if $host.target == .target and any($host.panes[]? | live_session;
                                            .agent == $session.agent and .id == $session.id)
        then "live" else (.at | strftime("%Y-%m-%d")) end) as $when
     | {text: title, detail: (if .machine == "" then $when else "\(.machine_label) · \($when)" end)}]
    + (if ($all | length) > 3 then [{text: "and \($all | length - 3) more", color: "overlay"}]
       else [] end);
