---
"flowmap": patch
---

Comparing with an earlier commit reads the repository with gix 0.91, which fixes a crash and runaway memory use on crafted pack data (GHSA-x494-mj8g-cj27). Flowmap still reads no system, user or repository Git config.
