# Todos are local parts of units of work

A todo lives in the repository’s records so you can keep a private reminder offline without
adding it to a shared GitHub project. Its key is distinct from a GitHub number. T3 and #3
can coexist, and removing T3 leaves the counter in place.

GitHub grouping runs first. A linked todo follows its issue, even a closed issue kept by a
pull request. This preserves the origin when two issues join one unit and lets the unit
leave Work as usual. The todo keeps its original note. The issue gets a copy, so editing
the public draft or unlinking the todo cannot erase a private note.

The records file is replaced on each write. Writers lock a separate file so the lock
survives that replacement. Creating an issue also needs to exclude another attempt for the
same todo while GitHub answers. A failed response can leave the outcome unknown. Check
GitHub and use `todo link` to recover an issue that was created.

As in ADR 0001, an older writer can drop unknown fields. Upgrade all writers before adding
todos to a repository.
