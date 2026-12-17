# Rust review: acme/rocket #114 at 74b430d

## Verdict: **FAIL**, 1 Blocker · 1 Major · 2 Minor

The cold gains are right, but nothing on CI runs them cold. See [the thread](https://github.com/acme/rocket/pull/114#discussion_r1) for what ann asked.

## Blockers

### `cold_start_overshoot` runs the cold gains warm on CI

The runner sits at 20 °C, so `ColdStart::new` never takes the cold branch:

```rust
// # Not a heading: a comment in code
let start = ColdStart::new(ambient, BLEND_SECS);
```

- [x] Pin the ambient temperature in the test to −40 °C
- [ ] Assert the gains the controller ends with, not only the overshoot

## Major

### 1. BLEND_SECS still has no comment

ann asked where 30 s comes from. The answer is in the thread, not in the code.

* [ ] Say where 30 s comes from, beside BLEND_SECS

## Minor

- [X] ColdStart::new takes f32 seconds; the rest of gimbal takes Duration.
- [x] The table in the description still has the old cold kp, 1.10.

Measured
--------

| Start  | Overshoot | Settles in |
|--------|-----------|------------|
| −40 °C | 4.1%      | 1.1 s      |
| 20 °C  | 1.2%      | 0.4 s      |

To run it again on the bench:

```bash
# Cold soak first
## then the test
cargo test -p gimbal cold_start_overshoot
```
