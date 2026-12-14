# Signals read what the status rules read

The fields `responded`, `comment_review`, `changes_by`, `decision`, `checks`,
`team_commented`, `last_word` and `latest_words` give what `rules::row` and
`rules::issue_row` work out, and the facts they work from, so that status rules written in
config can reach the same answers. The tests in `src/rules.rs` check this. Issue #7's rules,
each written as a test of field values alone, give each pull request and issue of the
fixtures the status the Rust rules give. They do the same for every pull request and issue
the other tests in that file build, through stand-ins for `row`, `rows` and `issue_status`.

`changes_by` is whoever made the last request for changes, `ChangesAsked::by`. It is not the
reviewers whose standing review asks for changes. A reviewer who asks for changes and then
answers in a review thread leaves a comment review, which replaces their standing review in
`reviewed_by`, though GitHub still counts their request. The last request is also what
`responded` is measured against. `changes_by` keeps its value after that reviewer approves.

`responded` is `no`, not empty, when nobody has asked for changes, so `responded:no` and
`-responded:yes` agree.

`team_commented` and `last_word` read comments by people only, as Needs Reply and Answered
do. Opening an issue is not a word, so an issue nobody has commented on has no `last_word`,
whoever opened it.

`latest_words` counts the words of the latest comment, which the issue query already reads
as plain text, and only when a person wrote it. When a bot wrote the latest comment,
`last_word` is about an earlier one, and counting the bot's words would let
`latest_words:<=2` call a long question short. Words are what whitespace separates, quoted
lines included. A comment with no text, such as a picture alone, has no count.

`decision` and `checks` are select fields. Their ids are the ones the status rules and the
details already use: `changes_requested`, and `passing`, `failing` and `running`.

The cost: `changes_by` names one person when two reviewers asked for changes. A later field
can name everyone whose request stands.
