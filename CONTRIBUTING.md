# Contributing

## Design and motion

Every design decision and every animation follows the platforms' own guidelines:

- Google: [Material Design 3](https://m3.material.io) and Android's guidance on
  [accessibility](https://developer.android.com/guide/topics/ui/accessibility/apps) and
  [haptics](https://developer.android.com/develop/ui/views/haptics/haptics-principles).
- Apple: the [Human Interface Guidelines](https://developer.apple.com/design/human-interface-guidelines),
  above all [motion](https://developer.apple.com/design/human-interface-guidelines/motion),
  [accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility) and
  [haptics](https://developer.apple.com/design/human-interface-guidelines/playing-haptics).

Read the page that covers your change before you design it. Where the two disagree, the platform the
code runs on wins: Material on Android, the HIG on iOS.

What to check before a change goes in:

**Motion**

- It has a purpose: it shows where something came from, where it went, or that a touch was noticed.
- It never makes anyone wait. What is underneath can be used while something leaves, and a new touch
  interrupts what is still moving.
- Durations are Material's steps: 50–200 ms for small things, 250–400 ms for larger ones, longer only
  for a whole screen. The further something travels, the longer it may take.
- Things that enter slow down, things that leave speed up, and things that stay on the screen do both.
  On Android use `ENTER`, `LEAVE` and `SETTLE` in `PageMotion`.
- What follows a finger follows it directly, without an animation of its own.
- Nothing repeats forever, unless it shows something live such as sound or progress.
- With animations turned off in the system's settings everything goes straight to its end state, and
  nothing is lost: motion is never the only sign that something happened.

**Touch and haptics**

- Targets are at least 48 × 48 dp on Android and 44 × 44 pt on iOS.
- Every gesture has a button or another plain way to do the same.
- Haptics mark single moments, use the system's constant for that meaning, and happen together with
  what is seen.

**Reading**

- Text has a contrast of at least 4.5:1, large text 3:1, in light, dark and every chat theme.
- Colour is never the only difference between two states.
- Text follows the system's text size, and every control has a name for screen readers.
