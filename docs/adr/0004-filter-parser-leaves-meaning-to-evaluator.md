# The filter parser leaves meaning to the evaluator

`filter::parse` in `src/filter.rs` reads a query into a tree and stops there. It does not
look up field names, and it keeps each value as written, with a flag that says whether it
was in quotes. The evaluator, which reads the fields from `fields::Registry`, decides what
a condition means from the type of its field. It checks that a key names a field, calls
`Operand::ago()` only on a time field and `Operand::is_me()` only on a people field, and
reports a value that the type cannot take.

What a value means depends on its field. `updated:<7d` asks for a time, but `label:3d` is
the label `3d`, and `@me` is the viewer only on a people field. The parser would need the
fields to tell these apart, and the registry holds a field for each loaded plugin, so it
is only known at runtime. Reading only the text keeps the parser free of the registry and
the plugins, and its tests need nothing but a query. The test
`a_relative_time_is_a_number_and_a_unit` checks that `label:3d` stays text.

The cost is that a query can parse and still be wrong: a field that does not exist, or a
value that its type cannot take, is found only by the evaluator. To make up for it, each
key and each value keeps its own span, so the evaluator's errors can point at the exact
part of the query, as the parser's errors do.
