# Values of your own are kept as JSON and read through the config

`gh-tui set` keeps a value under `fields` in the records file as JSON: an option's id, a
list of tags, a number, text, or true or false. The field's definition stays in the config,
and the value is read through it each time. A value that no longer fits its field, because
an option was taken out, a scale narrowed or the type changed, reads as no value. It stays
in the file, so it comes back if the field takes it again. As with the `inbox` map (0001), a
value with keys this version does not know, such as the `seen` and `rules_said` that values
set by hand on computed fields will keep, still loads. A missing `until` reads as `change`.

`set` keeps `until` as given, or the field's `until` at the time, rather than leaving it out
and reading the config later. The value says on what terms it was set, and changing a
field's `until` leaves the values already set as they were.

`set` does not use the network, so it cannot ask GitHub whether a number is a pull request
or an issue. It tells them apart by the basis, which it needs anyway: an issue's begins with
`issue.`. A field `on = "pr"` refuses an issue's basis, and the other way round. Clearing a
value needs no basis and skips the check, because removing a value that is not there does
nothing.

`[field.KEY]` is one table for every field that config defines. It is read into
`stored::FieldConfig`, whose keys are all optional, and checked as the config loads, through
`deserialize_with`, so a mistake fails at once and the error points at its table. Fields
worked out by rules will add `rules`, `extra` and `manual` to the same struct, and `same_as`
and `key` to an option. The check will tell such a field by its `rules`. A key that names a
built-in field is refused for now, because `[field.status]` will be how you change the
status rules.

`[repo."OWNER/NAME".field.KEY]` replaces `[field.KEY]` whole in that repository, as a view of
your own replaces a default view of the same name. The two tables are not merged key by key.

Besides the plan's five types for values you set (select, tags, scale, number and text),
`yes/no` is one too, because the plan's `started` field is a value you set.

The cost: a value that reads as no value gives no sign of why. The JSON of `list` prints it
as kept, so a script can still see it.
