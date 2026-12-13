# flowmap

## 0.2.0

### Minor Changes

- [#14](https://github.com/stevethedev/flowmap/pull/14) [`b1dc564`](https://github.com/stevethedev/flowmap/commit/b1dc564bf5cb2a6e902f46b039aca988be4ce8f3) Thanks [@stevethedev](https://github.com/stevethedev)! - Flowmap can update itself. Shortly after it starts, and every few hours, it looks for a newer release and offers to install it, with what's new; the download's signature is checked before anything installs, and Flowmap restarts on the new version. The More menu checks now, and turns the automatic checks off or on.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - Resting the pointer on a box dims what it does not touch, and pointing at a card lights its line. Traced, selected and hovered lines show their flow with moving dashes, and opening or closing a box glides the diagram into place. With reduced motion turned on, nothing moves.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - A new look for the diagram. Boxes take a shape and colour by kind: teal functions, plum stores, solid actors, folders with a tab, files with a folded corner. Each row reads `Exchange {given} For {got back}`, with every datum a chip you click to trace it. Selection and tracing are blue, and red now marks only problems. Light and dark themes both meet contrast checks, and the SVG export matches.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - One toolbar holds the project and use case, search (Cmd/Ctrl+K), Diagram or Outline, Compare, Diagnostics with its gap count, Export and a menu with Open folder and Find use cases. The canvas gets zoom controls and a status strip, and the side panel can be resized and hidden; Flowmap remembers its width.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - The diagram shows more as you zoom in. Zoomed out, boxes show their title, a red corner where there are gaps, and a count for each card, with a minimap on large diagrams. In between, cards show their data. Close up, everything shows. What you select or trace always shows in full.

### Patch Changes

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - A function taken out of an object a function returns now runs, so `const { mark } = useMarker(); mark(x)` is followed like `marker.mark(x)`. Custom React hooks used this way no longer leave an unresolved-call gap.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - Comparing with an earlier commit reads the repository with gix 0.91, which fixes a crash and runaway memory use on crafted pack data (GHSA-x494-mj8g-cj27). Flowmap still reads no system, user or repository Git config.

- [#20](https://github.com/stevethedev/flowmap/pull/20) [`61ebc67`](https://github.com/stevethedev/flowmap/commit/61ebc671ffbe75e5c3d8507d3ee153c074aba153) Thanks [@stevethedev](https://github.com/stevethedev)! - Lines go around boxes instead of through them. The exchanges between two boxes share one line, with a card that has a row for each, and the card sits on its line instead of over other boxes. The SVG export draws the same lines and cards.

- [#17](https://github.com/stevethedev/flowmap/pull/17) [`bc3f138`](https://github.com/stevethedev/flowmap/commit/bc3f13865c9b4a66b088ca65ac9139632e422690) Thanks [@stevethedev](https://github.com/stevethedev)! - A new logo: an F routed from a blue datum, in the app icon, the toolbar and the first-run screen.

- [#19](https://github.com/stevethedev/flowmap/pull/19) [`4358823`](https://github.com/stevethedev/flowmap/commit/43588239e07c4ca4e9459a12dfb1dce6e32bf955) Thanks [@stevethedev](https://github.com/stevethedev)! - A quieter toolbar: the project's name opens a menu with Open folder and Find use cases, controls have no borders until you point at them, Compare shows the commit as a chip you can clear, and a narrow window (below 900 px, and now down to 660 px) folds search, the modes and Export away.
