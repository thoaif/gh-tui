## What happens

After about **20 minutes** of flight the attitude estimate drifts away from the star tracker fix. It grows steadily, so it looks like gyro bias that the filter never learns.

![Attitude drift against flight time, bench-14](drift.png)

## Where it goes wrong

```mermaid
flowchart LR
  IMU[IMU 400 Hz] --> F[Sensor fusion]
  GPS[GPS 10 Hz] --> F
  ST[Star tracker 1 Hz] --> F
  F --> G[Guidance loop]
```

The bias state in `fusion::Ekf` is reset on every star tracker fix:

```rust
if fix.is_some() {
    self.bias = Vector3::zeros(); // drops what it learned
}
```

| Run | Minutes | Drift |
|---|---|---|
| bench-14 | 20 | 0.41° |
| bench-15 | 35 | 0.77° |

- [x] Reproduced on the bench
- [ ] Reproduced in flight

---

**cy** · team · 11 d ago

Confirmed on the bench. The reset should keep the bias and only widen its covariance. I will fix it as part of the stage 2 work in #108.

---

**kai** · 10 d ago

Still drifting on the latest build, about **0.4°** after 20 minutes.
