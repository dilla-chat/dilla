# Flow 22: seasonal effects

The copy of seasonal effects (spec `docs/superpowers/specs/2026-12-18-seasonal-effects-design.md`; plan
`docs/superpowers/plans/2026-12-19-seasonal-effects-phase-b.md`). Every key lives in `clients/desktop/strings/effects.ts`
under the prefix `effects.`, and `strings.flow22.test.ts` holds this list to that file byte for byte. The shared toast
keeps its `seasonal.` keys (flow 21).

## What happens

- **The switch.** Voice & audio › Sounds has a "Seasonal effects" switch right after "Seasonal sounds". It is on by
  default and local to the device. While it is on, its hint names the season, "Winter: 1 December – 6 January.".
- **Turning it off** lasts one holiday, by the same rule as seasonal sounds: its hint then says when it comes back
  ("Off for this holiday. On again from 7 Jan."), and on that day it is on again by itself. Turned off between
  holidays, it skips the next one; winter counts as a holiday, so turning effects off in December lasts until 6 January.
- **A change** says "Saved" on the row, or "Try again" when the device file refuses the write.
- **Search** finds the row by "snow", "winter", "holiday", "seasonal", "effects" and "animation".
- **Dates** are the local date. `{date}` is the day and short month, "7 Jan".

## Copy

- `effects.row.label='Seasonal effects'`
- `effects.row.hint='Winter: 1 December – 6 January.'`
- `effects.row.hintOffNow='Off for this holiday. On again from {date}.'`
- `effects.row.hintOffNext='Off for the next holiday. On again from {date}.'`
- `effects.command.shake='Shake it off'`
- `effects.saveFailed='Seasonal effects could not be changed. Try again in Voice & audio.'`
