# Seasonal effects

Status: interface design, asked for by Jonas on 2026-12-18. Written against `main` at `9e3afec`. It **replaces**
`2026-12-18-seasonal-snow-design.md` if that file was ever added (snow is now one of eleven effects), and it
builds on the seasonal sounds handover (`HANDOVER.md` of the sounds package: `theme_for(local_date)`, the
"Seasonal sounds" setting with `seasonal_off_through`, and the toast shown to an active user).

References, in `docs/design/signal/seasonal/`:

- `seasons.html`: the live prototype. Open it in a browser. The row of buttons under the mock window picks a
  holiday; drag the title bar back and forth, press "Shake the window" and "Let it settle", and move the pointer
  over things. The snowflake button and the buttons under the window exist only to try it.
- `seasons.reference.js`: the prototype's script, readable. **It is the reference for every number, colour and
  outline** that this document does not spell out. It is not code to port.
- `png/<holiday>.png` and `png/<holiday>-shaken.png`: each holiday settled, and half a second into a shake.
- `png/calendar.png`, `png/landing-rules.png` (and the `.html` of each): the summary sheets.

Decided by Jonas: everything is **drawn by the client with GPUI**, no image files; hats and crowns **may sit on
avatars**.

## 1. Intent

On holidays the whole app gets one light, playful effect that matches the seasonal sound set of that day.
Things fall through the window and treat the interface's boxes as solid (see the rules below), some settle on the top edges of parts of the interface, small decorations sit
on avatars and edges, and shaking the window or brushing with the pointer knocks things off. It never gets in
the way of reading, clicking or a call, and one switch turns it off.

Rules decided by Jonas on 2026-12-18:

- **Boxes are solid.** The host box of every ledge kind (not the sidebar, member list or chat column) is solid, so
  snow is never inside one. Flakes landing near a corner settle on the top; flakes hitting a side break (Jonas,
  2026-12-18): one that reaches the top, or a wall within a few px below it, lands there (a full pile absorbs it
  quietly); one that hits a wall lower breaks into 2 to 3 small, white, gravity-driven fragments that drift out and
  down a few px and fade in about 300 ms. Nothing slides or rolls along a box or a wall. A flake that is gone, or
  found inside a box that appears or moves, comes again at the top, off-screen, at a random x after a random delay.
  A box under a higher overlay is not solid. Loose and knocked pieces break on the sides and bottoms of boxes, into
  fragments like a falling flake (a ruling of 2026-12-18), and end quietly on top contact and in the 5 px corner band
  below a top; none bounces. The budget is unchanged and flakes are
  never reduced for this. A scroll removes the flakes it moves into a box, it never drags them. Snow keeps falling in
  the margins around a focused tile. A card shown full screen covers the window: the snow pauses.
- **Piled snow falls off whenever the layout or the view changes, all of it (Jonas, 2026-12-18).** On a resize, a
  reflow, or a view change (channel, DM, server, screen or voice view), every piece of piled snow is thrown, from
  where it lay, with no cap but the 900-piece budget (fragments count). A piece that would start inside a box is
  lifted just above its top and arcs off, ignoring that box until it has passed its span or 600 ms; no piece vanishes
  at the start. Loose pieces never rest or slide on a top: reaching one ends them. Nothing is thrown while a viewer is
  open or a full-screen card covers the layer. A flake that a box moves onto (the box moved, not the
  flake) is replaced quietly, with no burst. Snow is never thinned: what cannot fall at once stays (Jonas,
  2026-12-18). The room in the 900 budget is shared by the piles that shed, the same share of each. The rest stays
  piled on its box until the next reflow, following the ledge (only snow over the cap falls as room frees). Snow from
  a view that is gone falls over the next seconds as room frees up; none is lost (Jonas, 2026-12-18; not counting a
  residue under 0.4 px a column, and pieces boxed in by new content): a gone pile is kept (up to 256 gone piles, the
  oldest released first beyond that, the only way snow is ever lost), not drawn, and sheds from where it lay; the
  frames run until it is down (four piles at 40 % of their maximum, about 3 100 flakes, take about 8 s). A pile whose box
  changes width keeps the same amount of snow: narrower piles grow taller, and what goes over the cap falls (follows
  "never thinned", 2026-12-18). Nothing is shed under a viewer or a covering card, whatever else pauses the layer: the
  piles follow their boxes and the gone ones wait for the resume. Under battery saver
  or your own media full screen the piled snow falls right away (only it moves, the layer is idle again when it is
  gone); a hidden window throws it on the resume. Past 96 fragments a flake that hits a side is removed with no burst.
  Known limitation: a piece thrown off a wide box may sink into it before it fades; accepted for now (Jonas,
  2026-12-18). An inactive window keeps snowing; only a hidden window, battery saver, your own media full screen, an
  open viewer or a covering card stop it (Jonas, 2026-12-18, for now).
- **No snow in the top bar.** Nothing is drawn, spawned or piled there, and it is the ceiling for loose pieces.
- **No snow in the server rail** (the side menu with servers and messages). Its right edge is a wall (a flake that
  hits it breaks); it has no ledges. The channel sidebar is not included. With no top bar or rail, behaviour is as
  before.
- **An image or video shown full screen is always on top:** no snow is drawn while it is open, and frames stop.

## 2. Calendar

Use the sounds' resolver and its table as they are: same themes, same days, same local-date rule, same
priority (birthday, then single-day themes, then multi-day themes). Add one theme for effects only:

| Theme | Active | Note |
|---|---|---|
| `winter` | 1 Dec to 6 Jan | Effects only, no sound set. Lowest priority of all, so `lucia`, `christmas` and `new-year` replace it on their days. |

So: 12 Dec winter, 13 Dec lucia, 14 to 23 Dec winter, 24 to 26 Dec christmas, 27 to 30 Dec winter, 31 Dec and
1 Jan new-year, 2 to 6 Jan winter. 1 April 2029 is april-fools with easter the day before and after.

Resolve the theme when the layer draws a frame, never from a timer, so it changes at midnight without a
restart. The debug date override that auditions the sounds must show the effects too. `birthday` stays
unscheduled until it has a date.

## 3. Setting and notice

- A second Toggle next to "Seasonal sounds": **"Seasonal effects"**, on by default, local to the device.
- Same model as the sounds: persist `effects_off_through: Option<LocalDate>`; off while `today <=` that date.
  Switching off during a run sets it to the run's last day; outside a run, to the last day of the next run;
  switching on clears it. For effects, a **run includes winter**, so off on 10 December means off through
  6 January. The row says when it returns ("off until 7 Jan").
- **One toast per holiday for both.** Extend the sounds toast, do not add a second one:
  - both on: "Christmas sounds and effects are on until 26 Dec." "Turn off" turns both off for this run.
  - only one on: name that one ("Christmas effects are on until 26 Dec."), and "Turn off" turns that one off.
  - single-day: "... are on today."
  - winter (effects only, once per winter): "It snows in Dilla until 6 January."
- All the sounds toast's rules hold: only to an active user, once per window, nothing for a missed window,
  silent, marked as announced only when shown.

## 4. The layer

- One layer over each main window's own content, and under every popup, menu, dialog, palette, tooltip and toast
  (Jonas, 2026-12-21: "the popup is not over the fallen snow"). A dialog or popover keeps its pile on its top edge
  ("Keep piles on dialogs"): that pile is painted with the overlay, over its box and under anything opened over it,
  and goes when it closes. Secondary windows (the call overlay) have none.
- It takes no pointer events and no focus and is absent from the accessibility tree.
- One draw pass per frame; no element per particle. While nothing is animating (effect off, paused, reduced
  motion) no frame is requested.
- All motion is scaled by real frame time, capped at 50 ms a frame. Speeds below are per 16.7 ms.

### Drawing with GPUI

Draw with a `canvas` element and `PathBuilder` / `paint_path`, as `titlebar.rs`, `timeline.rs` and the
soundboard picker already do. The vendored GPUI (`gpui-pre 0.3.12`) has paths, quads, linear gradients and box
shadows on quads. It has **no radial gradient, no blur on a path and no additive blending**, which the
prototype uses for glows. So:

- A **glow** (candle halo, bulb, pumpkin, bonfire, firework flash) is two or three stacked translucent
  circles of growing radius and falling alpha, or a round quad with a box shadow. Match the prototype's
  size and overall brightness, not its falloff.
- Where the prototype adds light on light (fire, fireworks), draw the layers back to front with plain alpha.
- A two-tone shape (leaf, petal, feather, egg) is a base fill plus one or two smaller shapes on top.

If something here cannot be drawn well this way, say which and propose the nearest thing before building it.

## 5. Ledges: where things land and stand

A **ledge** is the top edge of a part that is on screen. A component opts in and reports its painted bounds;
the layer never searches for them per frame.

| ledge | most snow (px) | shape | wide |
|---|---|---|---|
| Voice panel | 8 | rounded 8 | yes |
| Composer | 9 | rounded 8 | yes |
| Embed, attachment card, image | 7 | rounded 8 | yes |
| Code block | 6 | rounded 8 | yes |
| Dialog and popover | 8 | rounded 12 | yes |
| ~~Server icon in the rail~~ | removed | | The rail is a no-snow region (Jonas, 2026-12-18). |
| Message avatar (36) | 5 | circle | no |
| Member list avatar (28) | 4 | circle | no |
| Reaction chip | 4 | rounded 8 | no |

"Wide" means 200 px or more: only those hold eggs, pumpkins and growing flowers. Avatars of 26 px and up
carry hats and crowns. Not ledges: text, list rows, buttons, the title bar, anything under 20 px wide, an edge
covered by something else.

Things sit **above** the edge, in the gap over the part, never over its content. The exception Jonas accepted:
a hat or a crown covers the upper rim of an avatar, never its middle (initials or face stay readable).

When a ledge moves, scrolls away, resizes or is removed, whatever is on it falls as loose pieces and the ledge
starts empty. Only what is on screen holds anything.

## 6. Falling things

Each falling piece has a depth `z` between 0.72 and 1.2 that scales its size and speed (not snow), a base
fall speed of `(0.35 + min(r, 2.5) × 0.38 + up to 0.25) × slow × z`, and one of four motions:

| motion | how it moves |
|---|---|
| drift (snow) | straight, plus a shared breeze `0.25 + 0.2 × sin(t × 0.0004)` and a sway `0.35 × sin(t × 0.0012 × s + phase)` |
| flutter (leaves, petals, feathers) | a pendulum: with `a = t × 0.0021 × s + phase`, sideways `0.6 × breeze + cos(a) × 1.25 × sway`, fall speed × `(0.5 + 0.5 × abs(cos a))`, rotation `rest + sin(a) × 0.85`. It swings wide and slows at each end. |
| tumble (confetti, streamers) | sideways `breeze + sin(t × 0.003 × s + phase) × 0.55`; flips around its long axis, showing a lighter back |
| rise (hearts, embers) | upward, sideways `0.5 × breeze + sin(t × 0.0016 × s + phase) × 0.5` |

`s` is per piece, 0.5 to 1.1. A piece that leaves the window is replaced at the far side it came from.

**Landing.** Snow builds a soft pile (section 7). Any other settling piece that crosses a ledge's top, at least
6 px in from its ends (22 % of the width on a circle), lies down there 70 % of the time, as itself, flattened
to 58 % height and turned to lie along the edge. A ledge holds at most `width ÷ (piece length × 1.1)` pieces.
Avatars wearing a hat or crown take none.

**Loose pieces** (knocked off): a sideways push, a small upward kick, then gravity 0.14 per frame, 1.5 %
sideways drag, tumbling. **A loose piece never lands again.** At most 900 pieces of all kinds exist at once.

## 7. The holidays

Counts are pieces in the air at "Steady". Sizes are half-lengths in px before depth. Colours are in the
`THEMES` table of `seasons.reference.js`; outlines are in its `SHAPES`, `SIT` and helper functions, named below.

### winter
Snow: 130 white dots, r 0.8 to 2.5, alpha 0.45 to 0.95, drift.
Piles: a row of heights, one per 2 px of ledge. A landing flake adds `r × 0.9` over five columns (weights
0.1, 0.2, 0.34, 0.2, 0.1). A full spot lets half pass. The maximum tapers to nothing over the last 10 px at each
end (42 % of the width each side on a circle). The base follows the rounded outline. Drawn as one shape per
ledge, heights smoothed (weights 1, 2, 3, 2, 1), white 96 % at the top to `#C4D8EC` 92 % at the edge, with a
soft `#8CC4F0` glow.

### lucia
- Snow as winter, 80 flakes.
- **Crown on every avatar** (`crown`, `candles`): a wreath of 13 overlapping green leaf dabs along the upper
  rim (from 149° to 31° left of top to right, about 118°), three red berries, and candles standing on it:
  five on a 36 px avatar, three on a 28 px one, tallest in the middle (7.5 px, 1.6 px shorter per 0.36 rad away,
  scaled by avatar ÷ 36). A candle (`candle`, `flame`) is a 2.5 px cream stick with a darker right side, a wick,
  and a teardrop flame 4.2 px high with a pale core and a small warm halo. The flame flickers
  (two sines, different per candle) and leans a little.
- **Advent arch** (`arch`) on the composer, 86 px from its right end: a 58 px wooden base, a triangular arch
  15 px high, seven candles stepping down 4 px each side of the middle.
- **Every candle is its own.** Out: a wisp of 4 grey smoke puffs rising from its tip, and it stays out for a
  random 1.8 to 6 s, then relights by itself.
  - Brush: only a candle within 4.5 px of the pointer goes out.
  - Shake: on each knock every lit candle has a `part × 0.4` chance to go out, **after a random 0 to 620 ms**,
    so they go one after another and some keep burning.

### christmas
- Snow as winter, 140 flakes.
- **Santa hat on every avatar** (`SIT.santa`): about 22 px wide on a 36 px avatar, scaled with it, sitting on
  the upper left rim, each with its own small random tilt. Red cap with a darker fold, white brim, white
  pompom, a faint shadow under the brim.
- **String of lights** (`lights`) under the title bar across the content: a dark wire sagging 26 px between
  hooks 150 px apart, five bulbs per span, colours cycling red, amber, green, blue, pink. A bulb is a small
  dark cap and an 8 px teardrop with a highlight. Every 900 ms the bright bulbs move on by one (one in three
  is bright, the others glow at about 45 %).
- Shake: each hat has a `part × 0.45` chance to fly off after 60 to 620 ms and **comes back on its own after
  2.6 to 6.2 s** (pops in over 320 ms); hats that stay wobble. The wire swings and settles (a damped spring).
  Each bulb has a `part × 0.3` chance to blink out for 0.3 to 1.4 s.
- Brush: knocks off the one hat under the pointer; a bulb within 9 px goes dark for 0.9 to 2.2 s.

### new-year
- Confetti (`SHAPES.confetti`): 54 pieces, 8 in 9 of them rectangles 2.6 to 4.2 by half that, gold, silver
  and blue, each with a lighter back, tumble. 1 in 9 is a **streamer** (`SHAPES.streamer`): a 42 px ribbon
  drawn as a travelling sine wave, 1.7 px wide with a 0.7 px highlight; streamers do not land.
- **Fireworks**, silent (`burst`): every 0.9 to 2.4 s a rocket leaves the bottom at a random x between 14 %
  and 86 %, climbs with a short trail for 0.6 to 0.8 s under gravity, and bursts: a 260 ms flash of 46 px, then
  64 sparks in two rings (full and 62 % speed) with trails, fading over 0.9 to 1.3 s. One burst in three is a
  "willow": 46 slower sparks, more gravity, fading over up to 1.8 s. Colour picked at random from five.
- Shake and brush: confetti lying on edges is thrown back up.

### valentines
- **Rose petals** (`SHAPES.rose`): 5 in 6 of 34 pieces, 4.6 to 6.8, four reds and pinks with a lighter
  highlight, flutter, land.
- **Hearts** (`SHAPES.heart`): the rest, 4.2 to 6.4, glowing pink, rise slowly from the bottom and do not land.
  A heart the pointer touches (within its size + 7 px) pops into seven small sparks.
- Shake and brush: petals swirl off.

### april-fools
Winter turned upside down: the same snow rises from the bottom, piles hang **under the bottom edges** of the
ledges, and knocked-off snow falls upward and leaves at the top. Nothing else differs.

### easter
- **Feathers** (`SHAPES.feather`): 16, 5.5 to 8, yellow, cream and white, with a quill and a lighter upper
  vane; the slowest, widest flutter of all (slow 0.34, sway 1.7). They land.
- **Painted eggs** (`SIT.egg`) on wide ledges: **6 to 9 per window, chosen at random**. Each egg picks, at
  random and independently: one of five pastel colours with a darker ink, one of three patterns (two zigzag
  bands, dots, three curved stripes), a size (scale 1.15 to 1.65 of a 10 × 14 px egg), a tilt of up to 14°, a
  ledge (weighted by width) and a place on it at least 28 px from another egg. An egg has a soft shadow under
  it, a shaded right side and a highlight.
- Shake: every egg wobbles; each has a `part × 0.45` chance to roll off after 60 to 620 ms, tumbling as it
  drops. Some stay. **A new egg appears 2.6 to 6.2 s later somewhere else, with a new colour, pattern, size
  and tilt.**
- Brush: rolls off the one egg under the pointer.

### valborg
- **Bonfire** (`fire`) standing on the voice panel, centred: two crossed logs 58 px wide and five flame
  tongues drawn three times (red-orange, orange, pale yellow at 100 %, 74 %, 44 % size), the middle tongue
  about 50 px high, each tongue's height and lean on its own sine so the fire never repeats. A warm glow of
  about 300 px radius around it, flickering.
- **Embers** (`SHAPES.ember`): 46, r 0.9 to 2, glowing, with a short tail; 70 % start at the fire, the rest
  along the bottom; they rise, wander and fade out by 12 % from the top. Nothing lands.
- Shake: the fire flares (up to 2.1 × height, decaying over about a second), the glow brightens and 30 sparks
  with trails shoot up.

### midsommar
- **Petals** (`SHAPES.petal`, 3 in 5 of 30, five colours) and **birch leaves** (`SHAPES.birch`, three greens,
  with veins), flutter, land.
- **Flower crown on every avatar**: a ring of green leaf dabs along the upper rim and nine flowers on it
  (seven on a 28 px avatar), spaced evenly with a little random offset.
- **Flowers growing on wide ledges**: one per 15 px, at a random place in its slot, on a thin stem 4.5 to
  11.5 px tall that leans at random and sways, 40 % with a leaf.
- Four kinds of flower (`flower`), picked at random per flower: daisy, cornflower, clover, buttercup, about
  5 to 6.5 px across.
- **Every flower is its own.** Shedding: four petals of its colour fly off, the head is gone (the stem stays,
  with a small green bud), and it grows back over a random 2.8 to 7 s **as a newly picked kind**.
  - Brush: only the flower within 6 px of the pointer.
  - Shake: on each knock every full flower has a `part × 0.42` chance to shed after 0 to 620 ms.

### halloween
- **Maple leaves** (`SHAPES.maple`): 26, 5 to 7.5, five autumn colours with dark veins and a stem, flutter,
  land.
- **Jack-o'-lanterns** (`SIT.pumpkin`) on wide ledges: 3 or 4 per window, random ledge and place, scale 1.15 to
  1.75 of an 18 × 14 px pumpkin, one of three faces (triangle eyes, round eyes, slanted eyes) picked at random.
  Five overlapping orange ribs, a green stem, a carved mouth, and the carving glows and flickers with a small
  warm halo.
- **Cobwebs** (`webs`) in the two top corners of the content: seven spokes over a quarter circle and five rings
  of sagging threads, up to about 75 px on the left and 105 px on the right. Spoke lengths are random per
  session. They grow from nothing over 9 s.
- **Spider** (`drawSpider`): light grey, about 13 px across, on a thread from the title bar's lower edge. It
  lowers itself 64 to 92 px, bobbing, at a random place between 42 % and 90 % of the width.
- Shake: each pumpkin has a `part × 0.45` chance to roll off and comes back after 2.6 to 6.2 s **elsewhere
  with a new face and size**; the webs are swept away and regrow; the spider pulls up for 1.8 s and comes
  down at a new place.
- Brush: rolls one pumpkin; a pointer within 16 px of the spider sends it up for 2.6 s.

### birthday
- **Confetti** as new-year in five party colours, 44 pieces.
- **Balloons** (`stepBalloons`, `drawBalloons`): up to 10. One rises from the bottom every 0.7 to 1.5 s,
  r 11 to 14.5, five colours, with a knot, a shaded side, a highlight and a 36 px wavy string. They float up
  and **gather under the title bar**, pushing each other apart and bobbing.
- **Party hat on every avatar** (`SIT.party`): a striped cone 17 px high with a pompom, random tilt, a random
  one of five colourways.
- Shake: balloons are pushed down and sideways and drift back; each has a `part × 0.2` chance to pop after 0
  to 500 ms; hats behave as the Santa hats and return in a new colour.
- Brush: a balloon the pointer touches pops into 16 pieces of confetti with a short flash. A new one rises
  after about a second.

## 8. Knocking things off

`part` is the share a knock tries to remove; `dir` is the push.

1. **Shake the window.** While the window is being moved, watch its horizontal speed. Each time the direction
   reverses and both movements were faster than 0.35 px per ms: one knock with
   `part = min(0.75, 0.3 + speed × 0.25)`, pushed the way the window was going. Vertical movement alone does
   nothing. While the window moves, falling pieces keep their place on the screen (shift them by the opposite
   of the window's movement), balloons lag behind and the string of lights swings.
   (A5, 2026-12-18: three fast reversals leave under 5% of each column, or under half a pixel; a deep pile ends under
   8%. A knock sheds only as much as the 900-piece budget has room for, the rest stays piled and is never
   thinned; knocked snow is loose, so it never lands. A column under 0.4 px is not knocked. While the layer is paused for
   any reason (hidden, battery saver, own camera or share full screen, a viewer, a covering card) or Reduce motion is on
   or the effects are off, a shake, a move and a brush do nothing at all and nothing is kept for later. Moving the window
   by a different size is a resize, not a shake.)
2. **Brush.** A pointer moving within 26 px above or 22 px below a ledge's top takes 80 % of the pile or the
   lying pieces within 16 px of it, and the single decoration it touches (per holiday above).
3. **Command.** "Shake it off" in the command palette, shown only while an effect is on: four knocks of
   `part` 0.6, 110 to 120 ms apart, alternating left and right. The window itself does not move.

**Nothing happens in unison.** A knock never removes decorations at the same instant: each candle, flower,
bulb, hat, egg, pumpkin and balloon draws its own chance and its own delay, and returns on its own timer. Where
a thing appears, and which colour, kind, size and tilt it has, is picked at random each time. Random choices
need not be reproducible across runs, but the simulation must take its random source as a parameter so tests
can seed it.

### What the platform allows

Shaking needs the window's position while it moves (`observe_window_bounds` is already used in `app.rs`).
Windows, macOS and X11 report it. A Wayland client is, as far as the designer knows, not told where its window
is, and Dilla ships with both `wayland` and `x11`. Confirm on KDE Wayland before building item 1. If position
changes do not arrive there, build items 2 and 3 only for that session type and do not guess a shake from the
pointer.

## 9. Care

- **Reduce motion hides the season entirely** (the signal `motion.rs` follows; Jonas, 2026-12-18: "reduced motion hides
  the season entirely, so normal mode"). With it on there is no layer: nothing falls, nothing is piled, nothing is
  drawn, nothing reacts (no shake, brush or command), and the app looks as it does with the effects off. There are no
  still forms any more (no still piles, hats, eggs and the like). Turning it on clears the snow at once, with nothing
  thrown; turning it off starts fresh. The seasonal sounds' toast still shows under Reduce motion: it is a sound, not motion (Jonas, 2026-12-18; "For Jonas" item 3, answered).
- **Paused** (no drawing, no timer) while: the window is hidden or minimised; it has not been the active
  window for 30 s (dropped 2026-12-18, for now: an inactive window keeps snowing); the system is in battery saver, where the platform says so; your own camera or share is
  shown full in the call stage. On resume everything is as it was.
- **Budget:** one draw pass; no layout or measuring per frame; no allocation per frame in the steady state.
  If three frames in a row take over 20 ms with the layer on, halve the falling pieces for the session.
  Report CPU use on a quiet channel with the layer on and off, for winter and for the heaviest other effect.
- Nothing is logged, sent or stored except the setting and the announced-window flag.
- Parity goldens and every screenshot test run with the setting off.

## 10. Strings

`settings.seasonalEffects.label` "Seasonal effects"; `.hint` "Snow in December, and something small on
holidays. Never covers what you read."; `.offUntil` "off until {date}";
`seasonal.notice.both` "{holiday} sounds and effects are on until {date}.";
`seasonal.notice.bothToday` "{holiday} sounds and effects are on today.";
`seasonal.notice.effects` "{holiday} effects are on until {date}."; `.effectsToday` "... are on today.";
`seasonal.notice.winter` "It snows in Dilla until 6 January."; `seasonal.notice.off` "Turn off";
`seasonal.command.shake` "Shake it off". Holiday names as the sounds handover has them.

## 11. Tests

- Pure: `winter` in the resolver: the December and January sequence in section 2, and that every date the
  sounds' test vectors name still resolves as before.
- Pure: `effects_off_through` for off during a holiday inside winter (through 6 Jan), off in November
  (through 6 Jan), off on 30 Mar 2029 (through 2 Apr), on again.
- Pure: which toast text shows for both on, only sounds, only effects, neither; winter's shows once.
- Pure, seeded: each motion's step; landing spreads snow over five columns and respects the tapered maximum;
  a lying piece respects the ledge's capacity and insets; a loose piece never lands.
- Pure, seeded: a knock's share at speeds 0.2, 0.35, 1 and 3 px per ms.
- Pure, seeded, **one by one**: after one knock of `part` 0.6 on Lucia, the candles that go out do so at
  distinct times within 620 ms and at least one stays lit; touching one candle puts out exactly one; each
  relights at its own time. The same three checks for Midsommar's flowers.
- Pure, seeded, **random**: two different seeds give different egg sets (place, colour, pattern); an egg that
  returns differs from the one that left in place; no two eggs on a ledge are within 28 px.
- Pure: a ledge that moves or disappears drops what it holds.
- Client: setting off creates no layer and requests no frames; Reduce motion does the same (no still form); turning
  it off again starts fresh.
- Client: the layer takes no pointer events (a button under a flake, a pile, a hat and a balloon still presses).
- Client: each pause condition stops frames; leaving it resumes with the same state.
- Client: the command exists only while an effect is on.

## 12. Open decisions (ask Jonas, do not pick)

1. **Balloons in front of the channel header.** On the birthday they bob over the server name and the header.
   Accept for one day, or keep them to the area above the conversation only?
2. **Winter's length:** 1 Dec to 6 Jan, or snow only on Lucia, Christmas and New Year?
3. **One switch or two:** "Seasonal sounds" and "Seasonal effects" separately (as specified), or one for both?
4. **Pauses:** 30 s unfocused, battery saver and your own full-view share. Right, or too careful?
5. **Wayland:** if a shake cannot be detected there, are brush and the command enough?
6. The ledge list and heights in section 5 come from one mock screen. Confirm them against the real components.

## 13. Decisions (Jonas, 2026-12-18)

1. Balloons: accepted over the header for the birthday.
2. Winter: 1 Dec to 6 Jan, as specified.
3. Two switches (sounds, effects), one shared toast per holiday, as specified.
4. Pauses: keep all three (30 s inactive, battery saver, own camera/share shown full). (Changed 2026-12-18, for now: an inactive window keeps snowing.) Settled things stay drawn, still, while paused (carried over from the snow decision).
5. Wayland: brush and command only; no shake, nothing guessed from the pointer, no KDE side channel.
6. Ledges: measure against the real components; use the table where they match and bring Jonas only the differences, in the plan.
7. Title-bar button: yes, a "seasonal" button shown only while an effect is active, its icon matching the active theme (snowflake in winter, and so on); it toggles Seasonal effects like the Settings switch.
8. Order: start the pure simulation and the layer now, in parallel with the settings redesign; wire the calendar, setting and toast once seasonal sounds land.
9. Winter goes into the shared sounds calendar (Jonas chose this knowing the sounds' runs then stretch through winter too, so turning sounds off on 24 Dec lasts until 6 Jan); the sounds' date tests change to match.
10. After "Turn off": "{holiday} sounds and effects are off until {date}." / "{holiday} effects are off until {date}." / winter "Snow is off until 7 Jan."
11. Under reduced motion the shared toast names sounds only (no effects or winter toast).
12. Build to the real interface: each part reports its real shape and size (message avatars 30 px, square voice panel top, the real radii); the spec's snow heights stay.

## Known limits

- The lift grace can attach to a different, new box: pieces may sink into it for up to 600 ms.
- Occluded or scrolled-out ledges become gone piles and drop their snow over time.
- The per-paint mouse listener closure is GPUI's own allocation.
- A popover above a ledge (within 26 px) still brushes it.
- The paused state is read one frame stale.
- Fast loose pieces can tunnel through thin boxes.
- Loose hits are tested at a point, not by the piece's radius.
- Fuzzy rounding in columns under 1.6 px makes a little snow.
- `knock_all`'s second pass can slightly exceed the share.
- A short box hit from below differs between flakes and loose pieces (flakes only fall).
- A piece thrown off a wide box on a resize or a view change may sink into it before it fades (accepted by Jonas,
  2026-12-18).
- The trailing side thins briefly during a big shake.
- `shake_window_with`'s vertical sawtooth (a test helper only).
