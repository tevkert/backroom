# A reference over the sample crate

## Common gotchas

- `Gadget::new(..).size(..)` in a section of no type documents nothing; neither does `main`.

## `Gadget` (`fn gadget(g: &mut Gadget)`)

- `Gadget::new(name)` → `.size(n)`, then `g.tweak()` in place.
- Bare names never count: `main`, `false`, `POST`, `size`.
- Arguments, macros and other types' paths aren't this section's: `rules![max_length(200)]`, `Tone::Loud(3)`, `helper(Gadget::sparkle())` (a crate function, not a method).

### `Globbed` (`sample::Globbed`)

- `.count()` — read-only; a nested owner section is its own.
