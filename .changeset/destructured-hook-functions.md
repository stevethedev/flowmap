---
"flowmap": patch
---

A function taken out of an object a function returns now runs, so `const { mark } = useMarker(); mark(x)` is followed like `marker.mark(x)`. Custom React hooks used this way no longer leave an unresolved-call gap.
