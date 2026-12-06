# Mitigation data

This document lists every **mitigation** the app currently contains (145 library entries across 21 jobs), and the **numbers**
behind each one, so you can see exactly how the timeline decides whether your party survives a boss's hit.

The app only models the level-100 form of each ability (for example, Bloodwhetting, not its lower-level
Raw Intuition form).

---

## How the math works (read this first)

When a boss ability lands on a player, the app works out the surviving damage in
this order:

1. **Percentage reductions apply first (Multiplicative)**
   A 20% Rampart and a 10% Reprisal together do **not** give 30%. The hit is
   scaled by `80% × 90% = 72%`, i.e. **28%** total reduction. Every tank also has the
   permanent 20% Tank Mastery reduction included in this step.
2. **Shields absorb whatever damage is left** after the percentage step. How a shield
   is sized depends on its kind (see *How a shield is sized*). Several shields on one
   player add together; they are drained in a fixed order (see *Shield drain order*).
3. **Lethal check.** A hit is flagged lethal (shown in red) when the damage that
   reaches HP — after reductions and shields — is at least the HP the player has
   going into that hit. By default every player enters every hit at full HP; a hit
   marked as not fully healed for a player lets that player enter it with the HP
   they were left with after the previous hit.

Effects that don't mitigate directly:

- **Max-HP buffs** (e.g. Thrill of Battle) temporarily raise a player's max HP,
  which raises the lethal threshold and makes max-HP shields applied during the buff
  bigger.
- **Healing modifiers** (e.g. Rampart's extra healing received, Temperance's extra
  healing given) make cure-potency shields larger while they are active.
- **Utility entries** (e.g. Macrocosmos, Summon Seraph, Essential Dignity) are planner
  markers. They show up on the timeline so you can see them in your plan, but they add
  **no mitigation of their own**. A few of them change other casts or gauges — Deployment
  Tactics takes a shield over, Recitation makes the next shield critical, Draw decides
  which cards can be played — and those effects are listed in the notes of the entry.
- **Heals** (regens, heals that wait for an HP threshold, heal-only abilities) are shown on
  the timeline but never counted: the planner does not add healed HP to a player.

The tables below use these words:

| Word | Meaning |
|---|---|
| Self | Only the caster is protected. |
| One ally | A single party member, never the caster. |
| One ally or self | A single party member, caster included. |
| Whole party | All 8 slots. |
| Boss debuff | Weakens the boss → all 8 slots benefit. |
| — | No recipient: a planner marker. |

In the **Recast** column "(GCD)" marks an ability cast on the global cooldown (recasts need
that long between them), "N charges" an ability that can be stored, and "inside X" an
ability that can only be cast while X is active (see *Gated abilities*). **Duration** is the
active window of the ability; a shield may outlast it (its own length is in the notes).

### How a shield is sized

- **Percent of max HP** (e.g. Divine Veil, Manaward): that percent of the max HP of the
  recipient or of the caster, as the ability says, at the moment it is applied. A max-HP
  buff running at that moment counts, and the shield keeps its size after the buff ends.
- **Cure potency** (healer shields): `potency × the caster's Mind × 0.0081`, then multiplied by
  every healing modifier active at the cast (below) and, for a critical heal, by 1.6. A healer's
  Mind and a tank's Strength are set on the roster tile (Mind is 6,490 when empty; Strength is optional). A pet's listed potency is first scaled by 0.65
  (the fairy's Consolation).
- **Tank potency** (Guardian, Bloodwhetting, Nascent Flash): `potency × the caster's Strength × 0.0085`
  when the caster's tank slot has a Strength; without one, the percent-of-max-HP estimate in the
  Effect column stands in for it. Healing modifiers and critical hits do not apply to it.
- Every shield is rounded to whole HP when it is applied.

**Healing modifiers** are listed in the Effect column as "+N% healing received" (every
player the effect reaches gets larger shields), "+N% healing given" (only the caster's own shields) and
the "GCD" variants (only shields cast on the global cooldown). They multiply together, count while the
effect is active (both ends included) and do not touch percent-of-max-HP or tank potency shields.

**Critical heals.** A cast of a shield that can be critical is critical when it is marked so in the
inspector or when Recitation made it so. Natural critical hits are not modelled. A critical shield is 1.6
times its size, and a single-target critical Adloquium or Eukrasian Diagnosis adds a second shield of the
same size (Catalyze, Differential Diagnosis).

### Shield drain order

A hit drains a player's shields in the order of the table, lowest number first (oldest first when two
are the same shield). A new shield replaces a standing shield of the same name (a refresh); shields of
different names stack. The Galvanize and Eukrasian shields share one slot, so only one of them stands on
a player at a time: the higher dominance replaces the lower one whatever the sizes, and an equal one
replaces the standing one only if it is larger than what is left of it (otherwise the new cast puts
nothing on that player).

| Drain order | Shield | Shared slot | Dominance in the slot | From |
|---|---|---|---|---|
| 1 | Crest of Time Borrowed | — | — | Arcane Crest |
| 1 | Tempera Coat | — | — | Tempera Coat |
| 2 | Tempera Grassa | — | — | Tempera Grassa |
| 3 | Blackest Night | — | — | The Blackest Night |
| 4 | Eukrasian Diagnosis | healer gcd | 2 | Eukrasian Diagnosis |
| 5 | Haima | — | — | Haima |
| 6 | Panhaima | — | — | Panhaima |
| 8 | Stem the Tide | — | — | Bloodwhetting, Nascent Flash |
| 9 | Guardian | — | — | Guardian |
| 10 | Divine Caress | — | — | Divine Caress |
| 11 | Shade Shift | — | — | Shade Shift |
| 11 | Manaward | — | — | Manaward |
| 12 | Divine Benison | — | — | Divine Benison |
| 13 | Intersection | — | — | Celestial Intersection |
| 14 | The Spire | — | — | The Spire |
| 15 | Eukrasian Prognosis | healer gcd | 2 | Eukrasian Prognosis II |
| 16 | Seraphic Veil | — | — | Consolation |
| 17 | Holosakos | — | — | Holos |
| 18 | Radiant Aegis | — | — | Radiant Aegis |
| 19 | Shake It Off | — | — | Shake It Off |
| 20 | Divine Veil | — | — | Divine Veil |
| 21 | Neutral Sect | — | — | Helios Conjunction, Aspected Benefic |
| 22 | Improvised Finish | — | — | Improvised Finish |
| 23 | Galvanize | healer gcd | 1 | Concitation, Adloquium |
| 24 | Differential Diagnosis | — | — | Eukrasian Diagnosis |
| 25 | Catalyze | — | — | Adloquium |


A shield ends when a hit absorbs it, when its length runs out, when another cast replaces or removes it
and, for Tempera Coat and Shake It Off, as described under *Special interactions*.

### Effects that start or end on a hit

Some effects follow the timeline's hits instead of a clock. In the game they start when a player takes
damage or end when a threshold is reached; the planner reads the same events from the boss hits:

| Ability | Effect | What happens | When |
|---|---|---|---|
| Damnation (WAR) | Primeval Impulse | starts, lasts 15s; without the trigger it starts when the effect ends | damage is taken (a hit that takes HP) |
| Shadowed Vigil (DRK) | Vigilant | resolves (heals); otherwise it heals when it runs out after 20s | HP falls below 50% |
| Living Dead (DRK) | Walking Dead | starts, lasts 10s | a hit that would kill the caster lands inside the window |
| Heart of Corundum (GNB) | Catharsis of Corundum | resolves (heals); otherwise it heals when it runs out after 20s | HP falls to 50% or below |
| Divine Caress (WHM) | Divine Aura | starts, lasts 15s; never starts without the trigger | its barrier ends (absorbed or run out) |
| Liturgy of the Bell (WHM) | its own window | ends after 5 counted hits | each hit that takes HP from the caster uses one stack; hits within 1s of the last counted one do not count |
| Excogitation (SCH) | Excogitation | resolves (heals); otherwise it heals when it runs out after 45s | HP falls to 50% or below |
| Riddle of Earth (MNK) | Earth's Resolve | starts, lasts 15s; never starts without the trigger | damage is taken (a hit that takes HP) |
| Tengentsu (SAM) | its own window | ends | the first hit lands on the caster |
| Tengentsu (SAM) | Tengentsu's Foresight | starts, lasts 9s; never starts without the trigger | a hit lands |
| Arcane Crest (RPR) | Crest of Time Returned | starts, lasts 15s; never starts without the trigger | its barrier is absorbed |


Two simplifications apply to the HP thresholds. HP is checked only at boss hits: a player enters each
hit at full HP, unless that hit is marked as not fully healed for them, and the heal itself is not added
to HP. An effect whose threshold is never reached still heals when it runs out. Superbolide's drop to 50% HP
does not trigger these effects (since patch 7.2), and the planner does not lower HP either.

A "hit that takes HP" is a hit that gets past the player's shields: a fully absorbed hit does not start
Earth's Resolve or Primeval Impulse. Hits at the same second as the trigger are still covered by what the
trigger ends. A bar on the timeline ends where the last of its effects ends.

---

## Tanks

Every tank has the permanent 20% Tank Mastery reduction inherently included.

### Paladin (PLD)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Holy Sheltron | 5s | 8s | 15% | Self |
| Intervention | 10s | 8s | 10% | One ally |
| Rampart | 90s | 20s | 20% + 15% healing received | Self |
| Guardian | 120s | 15s | 40% + 1000-potency shield (sized from Strength; 15% max HP without one) | Self |
| Bulwark | 90s | 10s | 20% | Self |
| Reprisal | 60s | 15s | 10% | Boss debuff |
| Divine Veil | 90s | 30s | 10% max-HP shield | Whole party |
| Passage of Arms | 120s | 5–23s (held) | 15% | Whole party |
| Hallowed Ground | 420s | 10s | Invuln | Self |

- **Holy Sheltron**: Knight's Benediction restores HP over 12s (250 potency per tick). Costs 50 Oath Gauge, which the planner does not track.
- **Intervention**: +10% if cast while Rampart or Guardian is active. Knight's Benediction restores the target's HP over 12s (250 potency per tick). Costs 50 Oath Gauge, which the planner does not track. The extra 10% needs Rampart or Guardian on the Paladin; the game does not say whether the target's own Rampart or Guardian would count.
- **Guardian**: With a Strength on the slot: 1000 potency x Strength x 0.0085. Without: 15% of max HP as an estimate.
- **Bulwark**: Block modeled as a flat 20% multiplicative reduction.
- **Divine Veil**: Shield is sized from the caster's max HP.
- **Passage of Arms**: Held/channeled: starts at the 5s minimum; drag the bar's right edge (or use the mit inspector) to extend up to 23s. Placing another Paladin mitigation inside the hold ends the channel early.

### Warrior (WAR)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Bloodwhetting | 25s | 8s | 10% + 400-potency shield (sized from Strength; 6% max HP without one) | Self |
| Nascent Flash | 25s | 8s | 10% + 400-potency shield (sized from Strength; 6% max HP without one) | One ally |
| Rampart | 90s | 20s | 20% + 15% healing received | Self |
| Damnation | 120s | 15s | 40% | Self |
| Thrill of Battle | 90s | 10s | +20% max HP + 20% healing received | Self |
| Reprisal | 60s | 15s | 10% | Boss debuff |
| Shake It Off | 90s | 30s | 15% max-HP shield | Whole party |
| Equilibrium | 60s | instant | Utility | — |
| Holmgang | 240s | 10s | Invuln | Self |

- **Bloodwhetting**: Shield lasts 20s. With a Strength on the slot: 400 potency x Strength x 0.0085. Without: 6% of max HP as an estimate. Also restores HP with each weaponskill (400 potency); heals carry no numbers here.
- **Nascent Flash**: Shield lasts 20s. With a Strength on the slot: 400 potency x Strength x 0.0085. Without: 6% of max HP as an estimate. The Warrior and the target are both healed (400 potency) by the Warrior's weaponskills; heals carry no numbers here.
- **Damnation**: Primeval Impulse starts when damage is taken (a hit that takes HP) and lasts 15s. Without one it starts when the effect ends. The regeneration is 300 potency per tick; shown, not counted.
- **Shake It Off**: Shield is sized from the caster's max HP. Shake It Off regen: 0s to 15s after the cast (shown, not counted). On cast it ends Thrill of Battle, Damnation, and Bloodwhetting still running on the Warrior (their bars are trimmed). The shield starts at 15% max HP and gains +2 percentage points per effect consumed → 15 / 17 / 19 / 21%. Stem the Tide from Bloodwhetting is a separate status and stays up. Also restores HP: 300 potency at once and a regen of 100 potency per tick for 15s.
- **Equilibrium**: Heal only.

### Dark Knight (DRK)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| The Blackest Night | 15s | 7s | 25% max-HP shield | One ally or self |
| Oblation | 60s, 2 charges | 10s | 10% | One ally or self |
| Rampart | 90s | 20s | 20% + 15% healing received | Self |
| Shadowed Vigil | 120s | 15s | 40% | Self |
| Dark Mind | 60s | 10s | 10% phys / 20% mag | Self |
| Reprisal | 60s | 15s | 10% | Boss debuff |
| Dark Missionary | 90s | 15s | 5% phys / 10% mag | Whole party |
| Living Dead | 300s | 10s | Invuln | Self |

- **Shadowed Vigil**: Vigilant resolves when HP falls below 50%, or when it expires after 20s. The 40% reduction is Shadowed Vigil's; the healing it grants when it resolves restores 1,200 potency and reduces no damage, and is not modeled.
- **Living Dead**: A hit that would kill the caster during the effect starts Walking Dead: 10s in which the caster cannot die. Walking Dead keeps HP at 1. Unless the Dark Knight is healed for their full max HP before it ends, they die when it ends; the planner does not check that healing. Also restores HP with each weaponskill or spell during Living Dead (1,500 potency); heals carry no numbers here.

### Gunbreaker (GNB)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Heart of Corundum | 25s | 8s | 15% | One ally or self |
| Aurora | 60s, 2 charges | 18s | Utility | One ally or self |
| Rampart | 90s | 20s | 20% + 15% healing received | Self |
| Great Nebula | 120s | 15s | 40% + +20% max HP | Self |
| Camouflage | 90s | 20s | 10% | Self |
| Reprisal | 60s | 15s | 10% | Boss debuff |
| Heart of Light | 90s | 15s | 5% phys / 10% mag | Whole party |
| Superbolide | 360s | 10s | Invuln | Self |

- **Heart of Corundum**: Catharsis of Corundum resolves when HP falls to 50% or below, or when it expires after 20s. The heal is 900 potency; the healing is not modeled.
- **Aurora**: Aurora regen: 0s to 18s after the cast (shown, not counted). Heal only. A regen of 300 potency per tick for 18s on the target or on the Gunbreaker.
- **Camouflage**: Only the flat 10% reduction is modeled; the parry-rate bonus isn't.
- **Superbolide**: Using it lowers HP to 50% of max HP (nothing if already below); the planner does not lower HP.


### Tank limit breaks

The three tank limit breaks are the same for all four tanks and do not stack with each other.

| Ability | Job(s) | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|---|
| Tank LB3 | PLD, WAR, DRK, GNB | — | 8s | 80% | Whole party |
| Tank LB2 | PLD, WAR, DRK, GNB | — | 12s | 40% | Whole party |
| Tank LB1 | PLD, WAR, DRK, GNB | — | 10s | 20% | Whole party |

Hidden by default in the Mit lanes: Tank LB2, Tank LB1.

---

## Healers

### White Mage (WHM)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Afflatus Solace | 2.5s (GCD) | instant | Utility | — |
| Afflatus Rapture | 2.5s (GCD) | instant | Utility | — |
| Afflatus Misery | 2.5s (GCD) | instant | Utility | — |
| Temperance | 120s | 20s | 10% + 20% GCD healing given | Whole party |
| Divine Caress | inside Temperance | 10s | 400-potency shield | Whole party |
| Plenary Indulgence | 60s | 10s | 10% | Whole party |
| Liturgy of the Bell | 180s | 20s | Utility | — |
| Liturgy of the Bell (end) | inside Liturgy of the Bell | instant | Utility | — |
| Aquaveil | 60s | 8s | 15% | One ally or self |
| Divine Benison | 30s, 2 charges | 15s | 500-potency shield | One ally or self |
| Asylum | 90s | 24s | +10% healing received | Whole party |
| Tetragrammaton | 60s, 2 charges | instant | Utility | — |
| Assize | 40s | instant | Utility | — |
| Benediction | 180s | instant | Utility | — |

- **Afflatus Solace**: Gauge: uses 1 Lily, gives 1 Blood Lily. Heal only. 800 potency.
- **Afflatus Rapture**: Gauge: uses 1 Lily, gives 1 Blood Lily. Heal only. 400 potency.
- **Afflatus Misery**: Gauge: uses 3 Blood Lily. An attack; it is here for its Blood Lily cost.
- **Divine Caress**: Divine Aura starts when the barrier ends and lasts 15s.
- **Plenary Indulgence**: Only the 10% damage reduction is modeled.
- **Liturgy of the Bell**: 5 stacks: each hit that takes HP from the caster uses one (a hit within 1s of the previous one does not count), and the effect ends with the last. Each hit that takes HP from the White Mage heals 400 potency; the stacks left when it ends or runs out heal 200 potency each. The healing is not modeled.
- **Liturgy of the Bell (end)**: Cast inside the effect, it ends Liturgy of the Bell at once. Added by hand; it is not created together with Liturgy of the Bell.
- **Tetragrammaton**: Heal only.
- **Assize**: Heal only.
- **Benediction**: Heal only.

### Scholar (SCH)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Aetherflow | 60s | instant | Utility | — |
| Sacred Soil | 30s | 15s | 10% | Whole party |
| Expedient | 120s | 20s | 10% | Whole party |
| Fey Illumination | 120s | 20s | 5% mag + 10% GCD healing received | Whole party |
| Concitation | 2.5s (GCD) | 30s | 360-potency shield | Whole party |
| Adloquium | 2.5s (GCD) | 30s | 540-potency shield | One ally or self |
| Deployment Tactics | 90s | instant | Utility | One ally or self |
| Recitation | 60s | 15s | Utility | Self |
| Emergency Tactics | 15s | 15s | Utility | Self |
| Protraction | 60s | 10s | +10% max HP + 10% healing received | One ally or self |
| Excogitation | 45s | 45s | Utility | One ally or self |
| Seraphism | 180s | 20s | Utility | — |
| Summon Seraph | 120s | 22s | Utility | Whole party |
| Consolation | inside Summon Seraph, 2 charges | 30s | 162.5-potency shield | Whole party |
| Dissipation | 180s | 30s | +20% GCD healing given | Self |
| Fey Union | 3s | instant | Utility | — |
| Indomitability | 30s | instant | Utility | — |
| Lustrate | 1s | instant | Utility | — |
| Energy Drain | 1s | instant | Utility | — |
| Whispering Dawn | 60s | 21s | Utility | — |
| Fey Blessing | 60s | instant | Utility | — |

- **Aetherflow**: Gauge: sets Aetherflow to 3. Can only be used in combat; the planner does not stop a cast before the pull.
- **Sacred Soil**: Sacred Soil regen: 0s to 15s after the cast (shown, not counted). Gauge: uses 1 Aetherflow, gives 10 Faerie Gauge (not while Dissipation is active). In the game the damage reduction typically outlasts the 15s field by about 3s; the planner uses 15s.
- **Fey Illumination**: Cannot be cast while Dissipation is active.
- **Concitation**: Only one shield of this kind stands on a player: it replaces one of lower precedence, is not applied over one of higher precedence, and against an equal one only a larger shield replaces it. When the cast is a critical heal (assumed in the inspector, or forced by another cast) the shield is 1.6x its size. While Seraphism is active it becomes Accession, with a 432-potency shield. Natural critical hits are not modeled; only a forced or marked critical heal counts.
- **Adloquium**: Only one shield of this kind stands on a player: it replaces one of lower precedence, is not applied over one of higher precedence, and against an equal one only a larger shield replaces it. When the cast is a critical heal (assumed in the inspector, or forced by another cast) the shield is 1.6x its size and a second Catalyze shield of the same size is added on a single target. While Seraphism is active it becomes Manifestation, with a 648-potency shield. Natural critical hits are not modeled; only a forced or marked critical heal counts.
- **Deployment Tactics**: Takes the target's own Galvanize shield over (what is left of it, for the time it has left) and puts it on every player; it does nothing if the target has none.
- **Recitation**: Within 15s, the next Adloquium or Concitation is a critical heal (a cast that takes another form is not affected); that cast uses this up. Within 15s, the next Indomitability or Excogitation costs no gauge; that cast uses this up.
- **Emergency Tactics**: While Seraphism is active it becomes Emergency Tactics (Seraphism), 1s recast. Within 15s, the next Adloquium or Concitation creates no shield (it heals instead); that cast uses this up. In game the barrier becomes healing of the same size; that healing is not modeled. Casting Seraphism does not reset a running Emergency Tactics recast.
- **Excogitation**: Excogitation resolves when HP falls to 50% or below, or when it expires after 45s. Gauge: uses 1 Aetherflow, gives 10 Faerie Gauge (not while Dissipation is active). Heals 800 potency; the healing is not modeled.
- **Seraphism**: Cannot be cast while Dissipation is active. Seraphism regen: 0s to 20s after the cast (shown, not counted). Can only be used in combat; the planner does not stop a cast before the pull.
- **Summon Seraph**: Cannot be cast while Dissipation is active.
- **Consolation**: 162.5 is the fairy's 250 potency times the 0.65 pet factor.
- **Dissipation**: Cannot be cast while Seraphism or Summon Seraph is active. Gauge: sets Aetherflow to 3. Can only be used in combat; the planner does not stop a cast before the pull.
- **Fey Union**: Cannot be cast while Dissipation or Summon Seraph is active. Gauge: uses the Faerie Gauge chosen on the cast. The amount is chosen on each cast, from 10 to 100 in steps of 10 (default 10). Heal only. 300 potency every 3 s while the Faerie Gauge drains by 10.
- **Indomitability**: Gauge: uses 1 Aetherflow, gives 10 Faerie Gauge (not while Dissipation is active). Heal only.
- **Lustrate**: Gauge: uses 1 Aetherflow, gives 10 Faerie Gauge (not while Dissipation is active). Heal only. 600 potency.
- **Energy Drain**: Gauge: uses 1 Aetherflow, gives 10 Faerie Gauge (not while Dissipation is active). An attack; it is here for its Aetherflow cost and Faerie Gauge gain.
- **Whispering Dawn**: Cannot be cast while Dissipation is active. Heal only.
- **Fey Blessing**: Cannot be cast while Dissipation or Summon Seraph is active. Heal only.

### Astrologian (AST)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Draw | 55s | instant | Utility | — |
| The Arrow | 1s | 15s | +10% healing received | One ally or self |
| The Spire | 1s | 30s | 400-potency shield | One ally or self |
| The Bole | 1s | 15s | 10% | One ally or self |
| The Ewer | 1s | 15s | Utility | One ally or self |
| Collective Unconscious | 60s | 10s | 10% | Whole party |
| Neutral Sect | 120s | 20s | +20% GCD healing given | Whole party |
| Sun Sign | inside Neutral Sect | 15s | 10% | Whole party |
| Macrocosmos | 180s | 15s | Utility | Whole party |
| Microcosmos | inside Macrocosmos | instant | Utility | — |
| Helios Conjunction | 2.5s (GCD) | 30s | Only as Helios Conjunction (Neutral Sect) | Whole party |
| Aspected Benefic | 2.5s (GCD) | 30s | Only as Aspected Benefic (Neutral Sect) | One ally or self |
| Exaltation | 60s | 8s | 10% | One ally or self |
| Celestial Intersection | 30s, 2 charges | 30s | 400-potency shield | One ally or self |
| Horoscope | 60s | 10s | Utility | — |
| Horoscope (activate) | inside Horoscope | instant | Utility | — |
| Earthly Star | 60s | 20s | Utility | — |
| Stellar Detonation | inside Earthly Star | instant | Utility | — |
| Essential Dignity | 40s, 3 charges | instant | Utility | — |
| Celestial Opposition | 60s | 15s | Utility | — |
| Helios | 2.5s (GCD) | instant | Utility | — |

- **Draw**: Every second cast becomes Umbral Draw. Gauge: sets The Arrow to 1, sets The Spire to 1, sets The Bole to 0, sets The Ewer to 0. Umbral Draw gauge: sets The Bole to 1, sets The Ewer to 1, sets The Arrow to 0, sets The Spire to 0.
- **The Arrow**: Gauge: uses 1 The Arrow.
- **The Spire**: Gauge: uses 1 The Spire.
- **The Bole**: Gauge: uses 1 The Bole.
- **The Ewer**: The Ewer regen: 0s to 15s after the cast (shown, not counted). Gauge: uses 1 The Ewer. Regen of 200 potency; the healing is not modeled.
- **Microcosmos**: Cast inside the effect, it ends Macrocosmos at once. Added by hand; it is not created together with Macrocosmos.
- **Helios Conjunction**: While Neutral Sect is active it becomes Helios Conjunction (Neutral Sect), with a 312.5-potency shield.
- **Aspected Benefic**: While Neutral Sect is active it becomes Aspected Benefic (Neutral Sect), with a 625-potency shield.
- **Horoscope**: A cast of Helios Conjunction or Helios while it is active moves its end to 30s after that cast (Horoscope Helios). Heals 200 potency when it ends or is read, 400 as Horoscope Helios; the healing is not modeled.
- **Horoscope (activate)**: Cast inside the effect, it ends Horoscope at once. Added by hand; it is not created together with Horoscope.
- **Earthly Star**: Giant Dominance: 10s to 20s after the cast (shown, not counted). The detonation heals 540 potency before 10 s and 720 after; the healing is not modeled.
- **Stellar Detonation**: Cast inside the effect, it ends Earthly Star at once. Added by hand; it is not created together with Earthly Star.
- **Essential Dignity**: Heal only.
- **Celestial Opposition**: Heal only.
- **Helios**: Heal only. 400 potency. Here it extends a running Horoscope.

### Sage (SGE)

| Ability | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|
| Kerachole | 30s | 15s | 10% | Whole party |
| Holos | 120s | 20s | 10% + 300-potency shield | Whole party |
| Panhaima | 120s | 15s | 200-potency shield | Whole party |
| Eukrasian Prognosis II | 2.5s (GCD) | 30s | 360-potency shield | Whole party |
| Eukrasian Diagnosis | 2.5s (GCD) | 30s | 540-potency shield | One ally or self |
| Zoe | 90s | 30s | Utility | Self |
| Pepsis | 30s | instant | Utility | — |
| Taurochole | 45s | 15s | 10% | One ally or self |
| Haima | 120s | 15s | 300-potency shield | One ally or self |
| Krasis | 60s | 10s | +20% healing received | One ally or self |
| Philosophia | 180s | 20s | +20% GCD healing given | Self |
| Physis II | 60s | 15s | +10% healing received | Whole party |
| Pneuma | 120s | instant | Utility | — |
| Rhizomata | 90s | instant | Utility | — |
| Ixochole | 30s | instant | Utility | — |
| Druochole | 1s | instant | Utility | — |

- **Kerachole**: Gauge: uses 1 Addersgall.
- **Holos**: Shield lasts 30s.
- **Panhaima**: Shield lasts 15s. The shield comes back 5 times after it breaks while the effect lasts, at the size it had when cast. Each unused stack heals 100 potency when the effect ends; that healing is not modeled.
- **Eukrasian Prognosis II**: Only one shield of this kind stands on a player: it replaces one of lower precedence, is not applied over one of higher precedence, and against an equal one only a larger shield replaces it. When the cast is a critical heal (assumed in the inspector, or forced by another cast) the shield is 1.6x its size. Natural critical hits are not modeled; only a marked critical heal counts.
- **Eukrasian Diagnosis**: Only one shield of this kind stands on a player: it replaces one of lower precedence, is not applied over one of higher precedence, and against an equal one only a larger shield replaces it. When the cast is a critical heal (assumed in the inspector, or forced by another cast) the shield is 1.6x its size and a second Differential Diagnosis shield of the same size is added on a single target. Natural critical hits are not modeled; only a marked critical heal counts.
- **Zoe**: Within 30s, the next Eukrasian Diagnosis, Eukrasian Prognosis II or Pneuma heals 50% more; that cast uses this up. In game the plain Diagnosis and Prognosis also use Zoe up; those casts are not in the library.
- **Pepsis**: Ends the caster's own Eukrasian Diagnosis or Eukrasian Prognosis shields on every player; it does nothing when there is none. Heals 450 potency for each Eukrasian Diagnosis and 350 for each Eukrasian Prognosis it removes; that healing is not modeled.
- **Taurochole**: Gauge: uses 1 Addersgall.
- **Haima**: Shield lasts 15s. The shield comes back 5 times after it breaks while the effect lasts, at the size it had when cast. Each unused stack heals 150 potency when the effect ends; that healing is not modeled.
- **Rhizomata**: Gauge: gives 1 Addersgall.
- **Ixochole**: Gauge: uses 1 Addersgall. Heal only.
- **Druochole**: Gauge: uses 1 Addersgall. Heal only. 600 potency.


### Gauges

Four healers have gauges the planner tracks, so that a cast that needs one is flagged when it is
short and a cast of a card that is not in hand is refused. Which casts change a gauge is declared on the
entries (the *Changed by* column). A cast that is short on a gauge is flagged as a conflict but still
counts; a card that is not in hand is blocked.

| Gauge | Job | Range | At the pull | Refills | Changed by |
|---|---|---|---|---|---|
| Aetherflow | SCH | 0–3 | 0 | — | Aetherflow (sets to 3); Sacred Soil (uses 1); Excogitation (uses 1); Dissipation (sets to 3); Indomitability (uses 1); Lustrate (uses 1); Energy Drain (uses 1) |
| Faerie Gauge | SCH | 0–100 | 0 | — | Sacred Soil (+10); Excogitation (+10); Fey Union (uses the amount chosen on the cast); Indomitability (+10); Lustrate (+10); Energy Drain (+10) |
| Addersgall | SGE | 0–3 | 3 | 1 every 20s (also before the pull) | Kerachole (uses 1); Taurochole (uses 1); Rhizomata (+1); Ixochole (uses 1); Druochole (uses 1) |
| Lily | WHM | 0–3 | 3 | 1 every 20s (counted from the pull) | Afflatus Solace (uses 1); Afflatus Rapture (uses 1) |
| Blood Lily | WHM | 0–3 | 3 | — | Afflatus Solace (+1); Afflatus Rapture (+1); Afflatus Misery (uses 3) |
| The Arrow | AST | 0–1 | 0 (1 with an Umbral first draw) | — | Draw (sets to 1); Umbral Draw (sets to 0); The Arrow (uses 1) |
| The Spire | AST | 0–1 | 0 (1 with an Umbral first draw) | — | Draw (sets to 1); Umbral Draw (sets to 0); The Spire (uses 1) |
| The Bole | AST | 0–1 | 0 | — | Draw (sets to 0); Umbral Draw (sets to 1); The Bole (uses 1) |
| The Ewer | AST | 0–1 | 0 | — | Draw (sets to 0); Umbral Draw (sets to 1); The Ewer (uses 1) |

### Astrologian: Draw and the cards

**Draw** alternates between an Astral Draw and an Umbral Draw, starting with the one the slot's
*first draw* setting gives. The setting is on the Cards row of the Astrologian's lanes. A card can only be
played while it is in hand; a cast of a card that is not in hand is a blocking conflict ("... is not in hand")
and counts for nothing in the damage math.

| Card | Drawn by | Required in hand to cast |
|---|---|---|
| The Arrow | Astral Draw | yes |
| The Spire | Astral Draw | yes |
| The Bole | Umbral Draw | yes |
| The Ewer | Umbral Draw | yes |

- **Astral first** (the default): nothing is in hand until the first Draw gives the Astral pair.
- **Umbral first**: the Astral pair is in hand from the start, as when you pull in the game, and the first
  Draw gives the Umbral pair.
- A Draw puts its own pair in hand and takes the other pair out of it. Playing a card removes it; the
  card is back with the next Draw of its kind.
- A Draw and a card cast in the same second resolve in file order.
- Inserting or deleting a Draw changes which kind every later Draw is, so several cards can become
  blocked at once. The Conflicts panel lists them.

---

## Melee DPS

| Ability | Job(s) | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|---|
| Feint | MNK, DRG, NIN, SAM, RPR, VPR | 90s | 15s | 10% phys / 5% mag | Boss debuff |
| Mantra | MNK | 90s | 15s | +10% healing received | Whole party |
| Riddle of Earth | MNK | 120s | 10s | 20% | Self |
| Shade Shift | NIN | 120s | 20s | 20% max-HP shield | Self |
| Tengentsu | SAM | 15s | 4s | 10% | Self |
| Arcane Crest | RPR | 30s | 5s | 10% max-HP shield | Self |

- **Riddle of Earth**: Earth's Resolve starts when damage is taken (a hit that takes HP) and lasts 15s. The regeneration is 100 potency; shown, not counted.
- **Tengentsu**: Applies to the next hit; that hit starts Tengentsu's Foresight: 10% for 9s. Tengentsu's Foresight also regenerates HP (200 potency); shown, not counted.
- **Arcane Crest**: Crest of Time Returned starts when the barrier is absorbed and lasts 15s. The reaper and nearby party members regenerate HP (50 potency); shown, not counted.

DRG and VPR contribute only Feint.

---

## Physical Ranged DPS

The three party-wide ranged mitigations (Troubadour, Tactician, Shield Samba)
do not stack mitigation.

| Ability | Job(s) | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|---|
| Troubadour | BRD | 90s | 15s | 15% | Whole party |
| Nature's Minne | BRD | 120s | 15s | +15% healing received | Whole party |
| Tactician | MCH | 90s | 15s | 15% | Whole party |
| Dismantle | MCH | 120s | 10s | 10% | Boss debuff |
| Shield Samba | DNC | 90s | 15s | 15% | Whole party |
| Improvisation | DNC | 120s | 15s | Utility | Whole party |
| Improvised Finish | DNC | inside Improvisation | 30s | 5% max-HP shield | Whole party |

- **Improvisation**: Improvisation regen: 0s to 15s after the cast (shown, not counted). Regenerates HP for 15s (100 potency); shown, not counted.
- **Improvised Finish**: Size steps with the time since Improvisation, every 3s: 5 / 6 / 7 / 8 / 10% of max HP. Cast inside the effect, it ends Improvisation at once. Created 15s after Improvisation.

---

## Casters

| Ability | Job(s) | Recast | Duration | Effect | Reaches |
|---|---|---|---|---|---|
| Addle | BLM, SMN, RDM, PCT | 90s | 15s | 5% phys / 10% mag | Boss debuff |
| Manaward | BLM | 120s | 20s | 30% max-HP shield | Self |
| Radiant Aegis | SMN | 60s, 2 charges | 30s | 20% max-HP shield | Self |
| Magick Barrier | RDM | 120s | 10s | 10% mag + 5% healing received | Whole party |
| Tempera Coat | PCT | 120s | 10s | 20% max-HP shield | Self |
| Tempera Grassa | PCT | inside Tempera Coat | 10s | 10% max-HP shield | Whole party |

- **Magick Barrier**: Despite the name, a flat magical reduction, not a shield.
- **Tempera Coat**: Cooldown drops 60s if the shield is fully absorbed.
- **Tempera Grassa**: Cooldown drops 30s if the shield is fully absorbed. Casting it consumes Tempera Coat — Coat's shield ends and is replaced by this party-wide shield.

---

## Special interactions

These are the cases where the app does something more involved than a flat
percentage. Each is intentional.

### Shake It Off consumes other Warrior mitigations (WAR)

**Shake It Off** grants a party shield, but in-game it also *ends* Thrill of Battle, Damnation and Bloodwhetting on the Warrior at the moment it is cast, buffing the shield for each one ended. The app models all of this:

- Each of those effects still running on the Warrior is **cut short** when Shake It Off fires: its active window ends right there, and its bar is trimmed.
- The shield starts at **15% of max HP** and gains **+2 percentage points per effect ended**, so it is 15% / 17% / 19% / 21% depending on how many were running.
- The shield part lasts 30s or until hits absorb it, whichever comes first. The regeneration it also gives lasts 15s and is shown, not counted. The bar ends where the last of them ends.
- Bloodwhetting's own Stem the Tide shield is a separate shield and stays up.

Because of this, placing Shake It Off *after* your other Warrior cooldowns ends them early — the timeline shows the trimmed bars so you can see it.

### Tiered mitigations — stronger at the start of the window

Several tank mitigations are stronger at the very start of their window. The app
stores an outer percentage for the full duration plus an inner "layer" for the
first seconds, and the two **multiply** during that overlap:

| Ability | Whole window | Extra layer | Combined while both apply |
|---|---|---|---|
| Holy Sheltron (PLD) | 15% for 8s | 15% for the first 4s | 27.75% |
| Intervention (PLD) | 10% for 8s | 10% for the first 4s | 19% |
| ↳ Intervention with the conditional bonus | 20% for 8s | 10% for the first 4s | 28% |
| Bloodwhetting (WAR) | 10% for 8s | 10% for the first 4s | 19% |
| Nascent Flash (WAR) | 10% for 8s | 10% for the first 4s | 19% |
| Heart of Corundum (GNB) | 15% for 8s | 15% for the first 4s | 27.75% |

### Intervention's conditional bonus (PLD)

**Intervention** gains an extra **+10%** reduction *if* it is cast while the Paladin's own Rampart or Guardian is active. The app checks this once, at the moment Intervention is cast: if either is running then, the bonus applies for Intervention's whole window, even if Rampart or Guardian ends sooner. The "with the conditional bonus" rows of the tiered table above give the numbers. Whether the target's own Rampart or Guardian would count in the game is not known, so only the Paladin's are checked.

### Max-HP buffs

Thrill of Battle, Great Nebula and Protraction temporarily raise the recipient's max HP. This does
two things: it raises the lethal threshold for hits during the window, and any shield applied *while the
buff is up* is sized off the larger max HP (and stays that size even after the buff ends). Buffs from
different sources multiply together.

### Passage of Arms is a "held" ability (PLD)

**Passage of Arms** is channeled. It applies a 5-second effect that refreshes while held, up to a maximum of **23 seconds**. On the timeline it starts at the 5-second minimum; you drag the right edge of the bar (or use the mit inspector) to extend it. While it is being held, the Paladin can't act — so if you place another Paladin mitigation inside the hold window, the timeline ends the channel early.

### Gated abilities — cast inside another ability's window

An ability marked "inside X" can only be used while X is active. It has no sub-lane of its own: it
sits on its parent's bar and is removed if you delete the parent. Where the table says it ends the
parent, placing it ends the parent's window at that second.

| Ability | Must be cast inside | Window | Ends the parent | Added with the parent |
|---|---|---|---|---|
| Divine Caress (WHM) | Temperance | first 30s | no | yes |
| Liturgy of the Bell (end) (WHM) | Liturgy of the Bell | first 20s | yes | no, by hand |
| Consolation (SCH) | Summon Seraph | first 22s, 2 charges | no | yes |
| Sun Sign (AST) | Neutral Sect | first 30s | no | yes |
| Microcosmos (AST) | Macrocosmos | first 15s | yes | no, by hand |
| Horoscope (activate) (AST) | Horoscope | first 10s | yes | no, by hand |
| Stellar Detonation (AST) | Earthly Star | first 20s | yes | no, by hand |
| Improvised Finish (DNC) | Improvisation | first 15s | yes | yes, 15s after it |
| Tempera Grassa (PCT) | Tempera Coat | first 10s | no | yes |

### Tempera Coat → Tempera Grassa (PCT)

These two are linked. **Tempera Grassa** can only be cast while **Tempera Coat** is active, and casting it **consumes** Tempera Coat — Coat's shield ends and is replaced by Grassa's party-wide shield (Coat's shield is not counted as absorbed). Cooldown refunds:

- If **Tempera Coat's** shield is fully absorbed by a hit, its cooldown drops by **60 seconds**.
- If **Tempera Grassa's** shield is fully absorbed, **Tempera Coat's** cooldown (the one it came from) drops by **30 seconds**.

Grassa is skipped when it is created together with Coat if Coat is known to be absorbed before the position it would take, and it cannot be cast when Coat is missing or already absorbed.

### Deployment Tactics takes a shield over (SCH)

**Deployment Tactics** takes the target's own Galvanize shield (from the Scholar's Adloquium or Concitation) over: what is left of it goes on all eight players, for the time it has left. The timer is not refreshed, so a Deployment Tactics with 10s of the shield left gives everyone 10s.

- On the timeline the shield ends on the Adloquium bar at that second and continues on the Deployment Tactics bar. In the Simple view and exports the Deployment Tactics is a badge on the Adloquium, whose chip lasts as long as the spread shield.
- A critical Adloquium's Catalyze shield stays on the Adloquium bar; only Galvanize moves.
- The copies meet the shields already standing on each player like any new shield (a standing Eukrasian shield is not replaced by it).
- With no Galvanize of the Scholar's on the target, the cast does nothing and is flagged as a conflict.

### Different shapes of a cast — forms

A cast can take another shape depending on what is active when it is cast, or on how many casts of
it came before.

| Ability | Form | When | Shield in the form | Recast in the form |
|---|---|---|---|---|
| Concitation (SCH) | Accession | while Seraphism is active | 432-potency | as usual |
| Adloquium (SCH) | Manifestation | while Seraphism is active | 648-potency | as usual |
| Emergency Tactics (SCH) | Emergency Tactics (Seraphism) | while Seraphism is active | as usual | 1s |
| Draw (AST) | Umbral Draw | every second cast | as usual | as usual |
| Helios Conjunction (AST) | Helios Conjunction (Neutral Sect) | while Neutral Sect is active | 312.5-potency | as usual |
| Aspected Benefic (AST) | Aspected Benefic (Neutral Sect) | while Neutral Sect is active | 625-potency | as usual |

### Casts that change the next cast — primes

| Ability | Lasts | Next cast of | What it does to that cast |
|---|---|---|---|
| Recitation (SCH) | 15s | Adloquium, Concitation | makes it a critical heal (not when it took another form) |
| Recitation (SCH) | 15s | Indomitability, Excogitation | it spends no gauge |
| Emergency Tactics (SCH) | 15s | Adloquium, Concitation | it creates no shield |
| Zoe (SGE) | 30s | Eukrasian Diagnosis, Eukrasian Prognosis II, Pneuma | its healing is 50% larger |

A prime is used up by the first cast it applies to inside its window.

#### Modifier casts in Simple view and exports

In the Simple view, the image export and the Discord share, a prime that a cast used up has no entry of its own: it shows as a small badge on that cast (the share adds "(+Zoe)" to its name). Clicking the badge selects the prime. Zoe used by Pneuma shows nothing, because Pneuma has no shield and these views do not show healing. A prime that nothing used is listed once, on the first hit of its window, marked "not used by a cast". The canvas still shows every prime as its own bar.

Deployment Tactics shows the same way: a badge on the Adloquium or Concitation whose Galvanize it took over (the latest cast of the same Scholar on the same target whose window is open). That chip then stays for as long as the spread shield does, and carries Recitation's badge as well when both apply. A Deployment Tactics with no Galvanize to take over keeps a chip of its own. Every other skill that changes a cast keeps its own chip:

| Skill | In Simple view and exports |
| --- | --- |
| Zoe, Recitation, Emergency Tactics | Modifier badge on the cast that used it |
| Deployment Tactics | Modifier badge on the Adloquium / Concitation it took the shield from; own chip when there is none |
| Neutral Sect, Divine Caress, Krasis, Fey Illumination | Own chip (they add a buff or a status, not a prime) |
| Dissipation, Seraphism | Own chip (utility entries, combat only) |

### Group mitigation view

The "Group mitigation only" filter decides per skill, and then per cast.

**Per skill** (which lanes and casts count as group mitigation). A skill counts when it reaches someone other than its caster and reduces damage (a percentage, a shield, an invulnerability or a spread shield) or anchors a party-wide window, and the following are added or removed by hand:

| Job | Counts as group mitigation | Does not |
| --- | --- | --- |
| PLD | Reprisal, Divine Veil, Passage of Arms, Tank LB3 (LB2 and LB1 start hidden) | Rampart, Guardian, Bulwark, Holy Sheltron, Intervention, Hallowed Ground |
| WAR | Nascent Flash, Reprisal, Shake It Off, Tank LB3 | Rampart, Damnation, Thrill of Battle, Equilibrium, Bloodwhetting, Holmgang |
| DRK | The Blackest Night, Oblation, Reprisal, Dark Missionary, Tank LB3 | Rampart, Shadowed Vigil, Dark Mind, Living Dead |
| GNB | Heart of Corundum, Reprisal, Heart of Light, Tank LB3 | Rampart, Great Nebula, Camouflage, Aurora, Superbolide |
| WHM | Plenary Indulgence, Temperance, Liturgy of the Bell, Asylum | Afflatus skills, Aquaveil, Divine Benison, Assize, Tetragrammaton, Benediction |
| SCH | Concitation, Adloquium, Sacred Soil, Fey Illumination, Summon Seraph, Expedient, Seraphism, Protraction, Recitation, Deployment Tactics | Energy Drain, Aetherflow, Dissipation, Indomitability, Lustrate, Excogitation, Whispering Dawn, Fey Blessing, Fey Union, Emergency Tactics |
| AST | Helios Conjunction, Aspected Benefic, Celestial Opposition, Collective Unconscious, Neutral Sect, Macrocosmos | Draw, The Spire, The Bole, The Arrow, The Ewer, Earthly Star, Horoscope, Exaltation, Celestial Intersection, Essential Dignity, Helios |
| SGE | Eukrasian Prognosis II, Eukrasian Diagnosis, Physis II, Kerachole, Holos, Panhaima, Philosophia, Zoe | Rhizomata, Pepsis, Haima, Pneuma, Ixochole, Taurochole, Krasis, Druochole |
| MNK | Feint, Riddle of Earth, Mantra | |
| DRG, SAM, RPR, VPR | Feint | Tengentsu (SAM), Arcane Crest (RPR) |
| NIN | Feint, Shade Shift | |
| BRD | Troubadour, Nature's Minne | |
| MCH | Tactician, Dismantle | |
| DNC | Shield Samba, Improvisation | |
| BLM, SMN | Addle | Manaward (BLM), Radiant Aegis (SMN) |
| RDM | Addle, Magick Barrier | |
| PCT | Addle, Tempera Coat | |

**Per cast** (which casts of those skills stay):

| Skill | The cast shows when |
| --- | --- |
| A tank's single-target cooldown (The Blackest Night, Oblation, Heart of Corundum) | it is cast on a healer or a DPS, or has no target yet; on the caster or another tank it hides |
| Another job's single-target cast (Adloquium, Eukrasian Diagnosis) | it is not on the caster alone |
| Helios Conjunction, Aspected Benefic | the Astrologian's Neutral Sect is up when it is cast (it then adds a shield) |
| Tempera Coat | a Tempera Grassa follow-up spread it |
| Zoe, Recitation, Deployment Tactics | in the per-hit views they are badges on the cast they changed (see above) |

### Non-stacking groups — same effect, counts once

Some mitigations are the *same in-game effect* even though several jobs have
them. If two party members bring the same one, you do **not** get double
reduction — only one applies at a time (a later cast just refreshes the timer).
The shared groups are:

| Group | Members | Effect |
|---|---|---|
| Reprisal | Reprisal (PLD, WAR, DRK, GNB) | 10% |
| Tank limit break | Tank LB3 (PLD, WAR, DRK, GNB), Tank LB2 (PLD, WAR, DRK, GNB), Tank LB1 (PLD, WAR, DRK, GNB) | Tank LB3: 80%; Tank LB2: 40%; Tank LB1: 20% |
| Kerachole | Kerachole (SGE), Taurochole (SGE) | 10% |
| Feint | Feint (MNK, DRG, NIN, SAM, RPR, VPR) | 10% phys / 5% mag |
| Physical-ranged party mitigation | Troubadour (BRD), Tactician (MCH), Shield Samba (DNC) | 15% |
| Addle | Addle (BLM, SMN, RDM, PCT) | 5% phys / 10% mag |

The same applies to any ability cast twice — two copies of the same job (e.g.
two Machinists' Dismantle) refresh rather than stack. Different jobs' *distinct*
abilities still stack normally.

### Shared recast

- Bloodwhetting and Nascent Flash (WAR) share one 25s recast.

Casting one blocks the other for that window — the locked-out one shows a faded, inert cooldown bar so
you can see why it is unavailable.

### Hidden by default

These entries are in the library but start hidden in the Mit lanes (show them in the Mitigation Layout):

- PLD, WAR, DRK, GNB: Tank LB2, Tank LB1
- WHM: Afflatus Rapture, Afflatus Solace, Afflatus Misery, Tetragrammaton, Assize
- SCH: Energy Drain, Indomitability, Lustrate, Excogitation, Whispering Dawn, Fey Blessing, Fey Union, Emergency Tactics
- AST: The Ewer, Helios
- SGE: Pepsis, Druochole

The Lily and Blood Lily gauge rows (WHM) and the Faerie Gauge row (SCH) also start hidden; the other
gauge rows start shown.

---

## What's simplified or left out

What the app currently does **not** model:

- **Healing.** Regens, heals that wait for an HP threshold and heal-only abilities are shown on the
  timeline but never added to HP; only shields and percentage reductions change the numbers. Entries that
  are only a heal are listed as planner markers.
- **Natural critical hits.** Only a heal marked critical (or made critical by Recitation) is critical.
- **Rotational and damage-step abilities** that happen to grant a small shield or heal (e.g. GNB Brutal
  Shell) are not implemented, and neither is the plain Diagnosis / Prognosis
  family that Zoe also affects in the game.
- **Gauges other than the healers'**: the Oath Gauge, the limit gauge and similar costs are
  not tracked.
- **Combat-only actions.** The game lets a Scholar use Aetherflow, Dissipation and Seraphism only in
  combat; the planner does not stop a cast before the pull.
- **Probabilistic effects** — GNB **Camouflage's** parry-rate bonus isn't modeled; only its flat reduction is.
- **The Simple Timeline View and the Share outputs** show each cast for the length of its window.
  They run no damage walk, so they do not show a shield ending when it is absorbed, a window ending on a
  hit, Tengentsu's Foresight, or the shield Deployment Tactics hands over. The canvas bars, the inspector
  and the damage chips do.

---

*Every number above is transcribed from the FFXIV wiki and stored per ability in
the app's mitigation library. If the game changes a value, the library is the
source of truth and this document follows it.*
