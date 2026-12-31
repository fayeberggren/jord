# Anatomy of gas and dust in galaxies

Research report, 23/12/2026.

**How to read it.** Every number links to its source. *Derived* marks arithmetic done here from sourced formulas, and *inference* marks a judgement that no source states. Prose uses a decimal comma, and formulas in code spans use a decimal point. For papers, the full text was downloaded and the abstract and cited passages were read, not every page. A_V is extinction in visual magnitudes, n is hydrogen atoms per cm³, and EM is emission measure (electron density squared times path length, in pc cm⁻⁶).

**The answer in short.** Real gas is mostly a record of pushes, and one nebula is a stack of them (section 7). Something swept it from one side, so it lies in sheets and shells with one hard edge, which look like filaments where they are seen edge-on. A noise field with the same power spectrum has none of this, because the power spectrum discards exactly the information that holds it.

## 1. The disc as a whole

**Phases.** A simulation of the solar neighbourhood that resolves supernovae and ultraviolet light gives these shares within 300 pc of the midplane ([KC23]):

| Phase | Temperature, density | Volume | Mass |
|---|---|---|---|
| Cold | [50–100 K, n 20–50][FE01]; molecular [10–20 K, n 10²–10⁶][FE01] | 2 % | 25 % |
| Unstable | between cold and warm | 20 % | 30 % |
| Warm neutral | [6.000–10.000 K, n 0,2–0,5][FE01] | 50 % | 35 % |
| Warm ionised | [8.000 K, n 0,2–0,5][FE01] | 10 % | 8 % |
| Hot | [10⁶ K, n 0,0065][FE01] | 15 %, varying twofold | negligible |

A 3D map of the real neighbourhood agrees: cold clouds sit inside unstable envelopes in a pervasive warm medium, and [41 % of the neutral mass is unstable][SH26].

**Layers.** Molecular gas is a layer with a Gaussian scale height of [71–81 pc][FE01]. Atomic gas has a full width of [230 pc][FE01] near the Sun, below 100 pc inside 3,5 kpc, and flares to about 3 kpc at the edge. Warm ionised gas reaches [1.000–1.800 pc][HA09].

**Opacity.** One hydrogen atom per cm³ over 1 kpc gives A_V 1,6, and A_V 1 needs 1,9 × 10²¹ atoms per cm² (derived from [DR03]). The gas column at the Sun ([about 11 solar masses per pc²][FE01]) would give A_V 0,5 face-on (derived). Backlit galaxies show face-on averages of [0,1 mag between arms and 0,3 mag in arms][DO00] in blue light, but dust in arms and rings can pass [2 mag at any radius][WK96].

**Lanes and arms.** Gas is compressed where it enters an arm, so the dust lane comes first and the glowing hydrogen follows downstream. The delay is [about 4–12 Myr][EG09] in galaxies where it could be measured; only 5 of 13 gave a clear offset. In NGC 628, bubbles downstream of the arm have mean radii [18 % larger][WA23] than those upstream.

**Feathers and spurs.** Thin dust lanes leave the main lane at a large angle and bend with the shear. They are clear and periodic in [20 % of 223 spirals][LV06]. Their spacing in M51 is [200 pc in the inner disc and 500–1.000 pc further out][LV06], and it is smaller where gas is denser, as gravity predicts. Stellar spurs run [1–5 kpc at about 50° to the arm][LV06].

**The web between arms.** Infrared images show the whole disc as a [quasi-regular network of filaments, shells, and voids][ME23], with filaments [50 pc to over 1 kpc long][ME23] and spacings near the turbulent Jeans length of a few hundred pc. About [30 % of the infrared light lies in filaments 25 pc wide, and so do 75–80 % of glowing regions][TH23].

**Holes in the neutral gas.** Twenty galaxies hold over [1.000 holes from 100 pc (the resolution limit) to 2 kpc, aged 3–150 Myr][BA11], with a size distribution of slope −2,9. They cover [0,3–4 % of the area in most spirals and up to 13 % in dwarfs][BA11].

**Shear.** It turns a round hole of 500 pc into an ellipse of axial ratio [0,5 within 50 Myr][BA11]. The mean ratio is 0,70, and only [5 % of holes older than 50 Myr are round][BA11] outside some dwarfs. In early spirals, holes are rarely older than [60 Myr][BA11].

**Vertical threads.** In the edge-on galaxy NGC 891, [over 120 dust structures][HS97] rise more than 400 pc above the plane, up to about 2 kpc. They hold [2 × 10⁵ to 5 × 10⁶ solar masses][HS97] each, at more than 10²¹ atoms per cm². Similar streamers elsewhere are [50–100 pc wide][HS97]. [Five of seven][HS99] massive edge-on spirals have them, and only those with glowing gas at the same heights.

**Bars, rings, and nuclei.** Bars have dust lanes along their [leading edges][MA03], straight in strong bars and [curved in weak fast ones][SM15]. The lanes end in a ring or a spiral. Central rings of molecular gas exist in [a third of nearby star-forming galaxies, with a strong preference for barred ones (59 %)][ST23]. Nuclear rings range from [tens of parsecs to a few kpc][CO10]. Nuclear dust spirals occur in [most of 123 galaxies][MA03].

**Flocculent discs.** In the simplest account, star formation spreads to neighbouring cells and shear stretches the result into short arms. It works [without any imposed spiral][ZO26].

## 2. Molecular clouds

- **Number and mass.** One catalogue holds [8.107 clouds with 1,2 × 10⁹ solar masses][MD17] in the Milky Way. The mass function has a slope of [−1,6 up to 10⁷ solar masses in the inner Galaxy, and −2,2 in the outer][RI16].
- **Size and density.** The most common radius is [30 pc, and mass grows as R^2.2][MD17]. Column density therefore hardly depends on size, but it ranges from [2 to 300 solar masses per pc²][MD17], or A_V 0,1 to 14 (derived).
- **Life.** Clouds live [10–30 Myr][CH20]. They spend 75–90 % of that without massive stars, and are gone 1–5 Myr after these appear. Clouds and glowing regions lie [100–300 pc][CH20] apart. Most dark clouds must therefore show no pink at all.
- **Cross-section.** In 3D dust, nearby clouds have a [core about 3 pc wide and an envelope about 11 pc wide][ZU21] (Gaussian widths). Density falls as r⁻² far out.
- **Filaments.** Of the dense gas (above 7 × 10²¹ per cm²), [more than 80 %][AR19] is in filaments; of all cloud gas, more than 15 %. The median width in nearby clouds is [0,10 pc][AR19]. This is disputed: [scale-free test images give the same peak][PA17], and widths vary along each filament. Vary the width; do not hard-code it.
- **Giant filaments.** They are [11–269 pc long and 1–40 pc wide, with aspect ratios of 3 to 117][ZU18]. The largest local one, the Radcliffe Wave, is [2,7 kpc long, about 1:20, and undulates by 160 pc][AL20].
- **Sheets that look like filaments.** Musca, long the model filament, is [probably a sheet seen edge-on][TR22].
- **Dark clouds.** An infrared survey found [11.303][PF09] in the inner Galaxy above 10²² H₂ per cm² (A_V 11, derived). A small globule such as Barnard 68 is [12.500 au (0,06 pc) across with two solar masses][B68].
- **Where they lie.** Every well-known cloud within 200 pc of the Sun lies [on the shell of the Local Bubble][ZU22]. Its radius is 165 pc and its age 14 Myr, and the clouds are sheets or filaments stretched along its surface. Perseus and Taurus lie on [a neighbouring shell, 156 pc across and 6–22 Myr old][BI21].

## 3. Glowing hydrogen

**Growth.** A hot star first ionises a ball (the Strömgren sphere) and the hot ball then expands. For 10⁴⁹ ionising photons per second in gas of n 100, the radius is 3 pc at first, 10 pc at 1 Myr, and 18 pc at 3 Myr. Its density falls from 100 to 18 to 7, and its EM to about 6.000 and then 2.000 (derived, formula 1). Turbulence [stalls the growth][TR14] once the pressures balance.

**Density.** Across six orders of magnitude, density goes as [size⁻¹][HH09]. Small regions are bright and hard, large ones faint and soft. This reflects different birth densities, not one path of ageing.

**Shape.** The glow breaks out of the thin side of its cloud and [stays steady for most of its life][HE05]. Orion is such a blister: a bright curved wall behind, open in front.

**Edges.** In the Orion Bar, cloud borders have structure down to [0,0002–0,002 pc][HB23]. The edge towards the star is steep, followed by a thick warm layer with several ridges, in a terraced 3D surface.

**Pillars.** Dense knots shade the gas behind them. The Eagle's pillars [lose 70 solar masses per Myr and last at most about 3 Myr][ML15]. Lines peak in the order of their ionisation energy at the tips, so there is a thin colour gradient: oxygen towards the star, then hydrogen, then sulphur.

**Colour.** Hydrogen-alpha is at [656 nm and doubly ionised oxygen at 500,7 nm][N44]. Oxygen is stronger where gas is hotter. In approximately real colours most of a region is [pinkish, a mixture of hydrogen's red and blue lines][N44].

**Number.** Infrared images show over [8.000 regions and candidates][AN14] in the Milky Way, about 1.500 of them confirmed. In 19 spirals, [23.000 regions][SA22] were found at 67 pc resolution, about 1.200 each. Their luminosity function has a slope of [−1,73][SA22] on average, shallower in arms than between them.

**Diffuse glow.** Ionised gas also fills [10 % of the volume at the midplane and 30–40 % at 1 kpc][HA09]. Its EM of [about 4,5][FE01] is a thousand times below that of a young region, and its sulphur and nitrogen lines are [relatively stronger][HA09].

## 4. Bubbles, remnants, and shells

**One supernova.** Its remnant expands freely, then adiabatically, then cools and forms a thin shell, then coasts (formulas 2–4). At n 1 the shell forms after [44.000 years at 23 pc][KO15]; at n 100, after 3.500 years at 3 pc (derived). It slows to 10 km/s, the random speed of ordinary gas, after about 1,8 Myr at 66 pc (derived). Real gas is uneven, and shell radii in two-phase gas are [about 30 % larger][KO15].

**Number.** The Milky Way has [1,63 ± 0,46 core collapses per century][RO21] and [294 catalogued remnants][GR19]. The Magellanic Clouds show those of the [last 20.000 years][BD10], which at the Galactic rate would be about 330 (derived).

**Superbubbles.** One supernova occurs per [100 solar masses of stars, spread over 3–40 Myr][KO17]. A cluster of 10⁴ solar masses thus explodes 100 times, once per 0,4 Myr. At n 1 its bubble reaches 135–250 pc after 10 Myr (derived, formulas 5 and 6). The lower value is nearer the truth, because the [wrinkled surface of the bubble mixes and cools][LA21], and radius then grows as t^½.

**Counts.** NGC 628 has [1.694 bubbles with radii of 6–552 pc and a median of 27 pc][WA23]. The slope of the size distribution is −2,2, and ages run from 7 to 42 Myr. After 40 Myr no massive stars are left to drive a bubble.

**Bubbles on bubbles.** [31 %][WA23] of the bubbles in NGC 628, and [29 %][SI12] of 5.106 in the Milky Way, have smaller ones on their rim or inside. This is the strongest measured sign that one event leads to the next.

**Rim against centre.** A swept shell with a thickness of 10 % of its radius is 4,4 times deeper along its rim than through its middle. The middle keeps 37 % of the original column, and the rim has 160 % of it. At 20 %, the ratio is 3 (derived for a full sphere in even gas). Every bubble must therefore look like a ring with a dim, not empty, middle. Observed shells are [20–40 % of the radius thick][KR13] in the infrared.

**How shells break.** Slowing shells ripple and [thicken to tens of per cent of the radius, with filaments inside][KR13]. Gravity then collects them if the disc is dense enough and [shear does not act first][PA02]. Magnetic fields [largely suppress][NT17] the small clumps and deform the shell, so smooth arcs are as real as beaded ones. Molecular gas in two real supershells lies [along the inner edges of the atomic walls, or as small clouds at the tips of tapering fingers][DA11].

**Old shells.** The supershell GS242−03+37 is [about 100 Myr old][EP18]. It was shaped by differential rotation, and clusters formed along its wall in order of age.

## 5. Reflection nebulae

Dust near a star too cool to ionise gas is lit instead. Grains [reflect about 65 % of the light they intercept, mostly forwards (mean cosine 0,57 in blue)][DR03]. Per grain, blue light at 0,44 µm is scattered 1,6 times as strongly as red at 0,65 µm (derived), and the stars are blue themselves, so the result is [blue][MER].

The Pleiades show the texture. The cluster and the dust [only happen to pass through the same region][PLE]. JWST sees striations there with at least [40–90 times more power across the magnetic field than along it][VI26], at every scale down to 0,0002 pc. Brightness follows `L × column / d²`, so it is sharply centred on the star. Dust between you and the star is brighter than dust behind it, because grains scatter forwards (inference).

Even far from stars, dark clouds have faint edges, lit by [ambient starlight][FG06]. High thin dust glows the same way, with a power law from [0,01 to 50 pc][MD16].

## 6. Planetary nebulae

A dying star like the Sun sheds its envelope in episodes, and each one leaves a layer. From the outside in:

- **Halo.** The old slow wind reaches up to [2,3 pc and is over 2.000 times fainter than the main shell][VI02]. At least [35 % of halos hold rings, up to 0,06 pc apart][CO04]. Where a companion star makes them, their spacing is wind speed times orbital period, which is [280 years][WE23] in the Ring Nebula.
- **Main shell.** It grows at [42 km/s and stays visible for 21.000 ± 5.000 years, up to 0,9 pc][JA13]. Surface brightness follows radius alone (formula 8).
- **Knots.** The shell breaks into about [20.000 globules][WE23] in the Ring Nebula, each 0,0008 pc wide (derived), and [23.000][MX05] in the Helix. Their tails are [1 to 100 heads long and point away from the star][MT06].
- **Colour layers.** In the Helix, ionised helium (blue) fills a core [0,34 pc across, inside a shell of doubly ionised oxygen (blue-green)][MB05]. Hydrogen and nitrogen (red) lie outside.

**Shape.** About [80 % of these stars' winds are round, but under 20 % of the nebulae][DC20], and companion stars are the favoured cause. A [close companion leaves a dense waist with lobes; a wide one leaves spirals and arcs, and puts the star off-centre][DM23]. In a sample of 255, [26 % are round, 61 % elliptical, and 13 % bipolar][MA00]. About [3.500 are known][KW14].

## 7. How one nebula gets its own shape

A nebula is a stack of events, and each event acts on what the earlier ones left.

### Young stars carve their cloud

**Jets come first.** They run at [100–1.000 km/s][FRK] and end in bow shocks. Their speed varies with periods of [a few tens, a few hundred, and a few thousand years][FRK], so at 200 km/s the knots lie roughly 0,006, 0,06, and 0,6 pc apart (derived). The axis [swings by a few degrees in 400–50.000 years][FRK], which draws S-shaped chains. Outside light or wind bends them into [C shapes][BR00]. Chains of [2–8 pc][MG03] exist. The outflow leaves a [cavity that widens with time][FRK], and the star [lights its walls][HH24].

**Then light and wind.** The slope of the gas density around the star decides the outline. On a steep slope the glow [streams out on the thin side; on a shallow one it stays a rounder, thicker shell][AH06]. The wind blows a smaller bubble inside, [off-centre from birth and only 10–20 % of the volume][MK15]. Orion's outer shell is [2,7 pc in radius, centred 1,5 pc away from its star, and 0,2 Myr old][PB20]. It has a [bulge 1,3 pc wide][KA22] where jets had weakened the cloud before.

**Pillars and globules.** A bump in the swept shell folds in on itself and becomes a pillar, and [narrower bumps give longer pillars][TA12]. A bump half as wide as high grew [3,5 times longer in 0,5 Myr][TA12]. Where the cloud's turbulence pushes as hard as the glowing gas, [free globules][TB12] drift into the glow instead. The light squeezes a globule, stars form along its axis after a time that goes as [flux^(−1/3), and very strong light only disperses it][BI11].

### What a massive star leaves before it explodes

- **Late winds.** Its first wind blows a bubble (formula 12). A slow dense wind follows, and then a fast one that [breaks the slow shell into pieces][DW07]. After a red supergiant these are [large and irregular, after a luminous blue variable a small regular lattice][VM12]. NGC 6888 is such a shell, [7,6 × 5,0 pc, with a skin of oxygen light outside the hydrogen][MO00].
- **A merger of two stars** probably made the three rings of SN 1987A, [20.000 years before the explosion][MP07]. The inner one is [0,2 pc in radius][BA25], and the outer ones lie [0,4 pc above and below it][MP07]. The blast later lit [26 separate spots][BA25] on the inner ring.
- **Motion.** About [25 % of O stars][CA24] run away from their birthplace. They push a bow shock [0,01–2 pc ahead][BS26] (formula 13). If it holds more than [1,5 solar masses][ME15], the remnant becomes lopsided: free in front, channelled down the empty wake behind.

### The explosion

**How long it shows.** You see the star's own matter until the blast has swept up about as much mass again (formula 14). For 5 solar masses at n 1 that takes 1.600 years and 3,3 pc (derived). After that, the surroundings decide the shape (inference).

**Lopsidedness.** A collapsing star explodes through a few hot bubbles. The remnant Cas A, about 350 years old, still shows them:

- Its interior has [about six cavities][MF15], whose cut edges appear as [rings 0,5–2 pc across][MF13].
- A [web of filaments down to 0,01 pc][OR25] lies inside. In simulations, the returning shock erases it by about 700 years.
- Two opposite streams, [40° in half-angle][MF13], run at [8.000–15.000 km/s][LF18], against 4.000–6.000 for the shell.

So a few large plumes describe a collapse better than noise does. Exploded white dwarfs were [thought to leave rounder remnants][LF18], but a corrected analysis [finds no clear difference][LE25].

**Fingers.** Where the ejecta slow down, they grow fingers. The small-scale texture is [the same however clumpy the ejecta were; clumps change only the large scales][MD23]. A clump dents the outer shock only if it is at least [100 times denser than the ejecta around it][WC00]. So fine texture can be generated, but each large feature needs its own random values (inference).

**Elements and colours.** Iron-rich plumes can [overtake the layers outside them, so that iron ends up outside silicon][OR21].

| Light | Colour to the eye | Where it shows |
|---|---|---|
| Doubly ionised oxygen, 500,7 nm | Blue-green | Oxygen-rich ejecta; gas freshly shocked at over 100 km/s |
| Hydrogen 656,3 nm, nitrogen 658,4 nm | Red | The star's old wind and swept-up gas; cooled shocks |
| Sulphur, 671,6 and 673,1 nm | Deep red | Inner ejecta; dense, cooler cores |
| Ionised helium, 468,6 nm | Blue | Only next to the hottest sources |
| Iron | Mostly invisible | [X-rays][LF18] and infrared |

Shards of Cas A differ in colour [because their composition differs][CAS]. Published images often reassign colours, so use the wavelengths. Places without a link are general knowledge.

**A pulsar inside** blows a second bubble (formula 15). It speeds up as it grows, so fingers of ejecta reach into it, [up to a quarter or a third of its radius][PK14]. That is the Crab: [orange, mostly hydrogen filaments around a bluish glow][CRB] from fast electrons. Dense filament cores shine in neutral oxygen, inside a [fluffier spread of doubly ionised oxygen][BL25].

### What the blast meets

**Clouds and walls.** Inside a denser cloud the shock slows to `v sqrt(n / n_cloud)`, and it crushes a cloud of radius a in [`sqrt(n_cloud / n) a / v`][PF05]. The Cygnus Loop, 35 pc across, gets its outline from [separate clouds, not from a cavity wall][FE18]. A molecular cloud lights its western edge, small clouds in the east were reached less than 1.000 years ago, and in the south it breaks out where n is below 0,1.

**Channels.** The blast [leaks out through thin channels][MZ15] where they exist. In a turbulent cloud without them, [the mean density sets its size][ZC18].

**Threads are sheets.** The shock is like a crumpled sheet, bright [where it meets dense gas or where a ripple is seen edge-on][VEI]. In one Cygnus Loop filament the glowing layer is about 0,01 pc thick and [0,5 pc deep along the line of sight][RA20]. So a thin, rippled shell of real gas draws the threads by itself.

**Colour tells the time since impact.** The fastest shocks ([240–650 km/s][VU24]) draw thin, faint hydrogen threads at the front. In denser gas ([100–160 km/s][VU24]), oxygen lights up first, and hydrogen and sulphur follow as the gas cools. A filament hit [about 1.200 years ago][RA20] is still rich in oxygen light. Fresh contacts are [smooth blue-green arcs, older ones fluffy and red][VEI].

**Neighbours.** Bubbles of stars born together [merge at about 1 Myr][KR14]. Where two superbubbles collide, the wall between them turns into [cold filaments and clumps of up to 3 pc][NT11]. The best candidate for two colliding remnants, [11.400 years apart in age][FO26], may be a chance alignment.

### Order and random values (inference)

| Step | Event | Values to draw for each object |
|---|---|---|
| 1 | Cloud | Mean density; direction and steepness of its slope; turbulence; field direction |
| 2 | Stars | Places on the filaments; masses, which set light, wind, and lifetime; velocities |
| 3 | Jets | Axis, opening angle, swing, burst times |
| 4 | Light and wind | Places and widths of the bumps that become pillars |
| 5 | Late winds | Number of episodes; speed, mass, and duration of each; ratio of equator to pole |
| 6 | Explosion | Energy; ejected mass; 3–8 plumes with direction, width, and speed; streams or none |
| 7 | Blast meets surroundings | None: this follows from steps 1–5 |
| 8 | Pulsar | Power, axis, velocity |
| 9 | Later | Neighbours' explosions, shear, filling in |

To find the gas at a point, start with the newest event that covers it. In a cavity there is only hot gas, apart from clouds not yet crushed. In a shell, formula 16, with the radius in that direction, gives the place from which the gas was swept. Ask the older events about that place, and multiply the density by the compression (formula 10). Old walls and pillars are thus carried into newer shells, bent and squeezed, so the shape tells its history. The cost grows with the number of events that cover the point, O(events).

## 8. Order between the scales, and why noise looks wrong

**What noise gets right.** Column density has a power-law spectrum with an exponent near −3 (measured: [−2,9 ± 0,1][MD16]) and no break from 0,01 to 50 pc. Densities in quiet clouds follow a log-normal distribution. Clouds that form stars have a [power-law tail above A_V 3–5][KA09].

**How wide is the distribution?** Turbulence theory gives formula 9, with b from [about 1/3 for swirling to 1 for squeezing motion][FE10]. Squeezing happens mostly in swept shells and makes the spread [three times larger][FE10]. In the 3D map of the cold phase, however, the spread is only [0,485, for Mach numbers of at most 1,5][SH26]. Most contrast in such gas comes from the change of phase and from sweeping, not from turbulence inside clouds.

**What noise gets wrong.** One paper tested this directly. A log-normal fractal model, tuned to match the spectrum and brightness distribution of the Large Magellanic Cloud, [lacks the obvious filaments, holes, and shells seen by eye, and the sharp transitions from bright to dim][EL01]. Those transitions carry little of the light, so they hardly affect the spectrum. Sharpness is invisible to the power spectrum, so matching it proves nothing. The missing information is in the [phases of the waves][BL16], which are most aligned in fast flows with strong magnetic fields.

The structured part can also be measured. Splitting a map of the Polaris cloud into a Gaussian and a coherent part shows that the [filaments, nested inside filaments, dominate at nearly all scales][RO19].

**Direction.** Thin gas lies along the magnetic field, for example as [atomic fibres][CL14] on the wall of the local cavity. Dense gas lies across it. The change comes at about [10^21.7 atoms per cm²][PL16], or A_V 2,7 (derived).

**What the eye reads as real** (inference, in order of effect): edges that are hard on the side facing the cause and soft on the other; rings with a dim centre around a star group; continuous, branching filaments 10 to 100 times as long as wide; empty regions with a shape of their own; small structures placed on large ones; neighbours that agree in direction but differ in age.

Noise fails all six: its peaks and hollows mirror each other, its edges have one softness everywhere, and it has no centre and no direction.

## 9. Other kinds of galaxies

| Kind | What the gas looks like |
|---|---|
| Lenticular | [22 % of early-type galaxies][YO11] have detectable molecular gas. Where there is much: [discs 50 %, rings 15 %, bars with rings 10 %, spirals 5 %, disturbed 20 %][AL13]. The gas is [smooth and regular][DV22], because shear in the deep potential stops it from breaking up. Draw fine smooth rings, not clumps |
| Elliptical | [Half][LA05] show dust in their central region in Hubble images. In a cluster centre, NGC 1275 has [threads 6 kpc long and only 70 pc wide][FA08], held by magnetic fields |
| Dwarf, irregular | [306 holes in 41 dwarfs, 38 pc to 2,3 kpc][PO20]. There is little shear, so holes are [rounder and live longer][BA11]. Below a rotation speed of [120 km/s][DA04] there are no thin dust lanes: the dust layer is thick and diffuse |
| Starburst | M82 has plumes of dust and glowing gas leaving its centre as [bundles of filaments about 100 pc long and 5–9 pc thick, with edge-brightened bubbles][BO24]. The wind reaches at least [11 kpc][BO24] |

## 10. Models that build gas from causes

| Model | Right | Wrong or missing |
|---|---|---|
| [Voids and supernova shells][HO06] in a box; only momentum is conserved when shells meet | Shells, voids, filaments, and a power-law spectrum (slope about −3,4) from events alone. It shows that building gas from events works | No clusters of explosions, disc, rotation, cooling, or dust |
| [Superbubble population][OC97] | Size distribution and porosity in closed form | Sizes only, no picture |
| [WARPFIELD population][PE20]: each star group has a mass and an age, and a 1D model gives its shell and light | Matches the statistics of the Galaxy's hydrogen sky. Closest to state as a function of age | Each region is a sphere, and the gas between them comes from a separate simulation |
| [Self-propagating star formation][MI14]: 100 pc cells, 10 km/s spread | Flocculent arms and radial profiles, fast | Must be stepped through time |
| [The same as a point process][ZO26] in continuous space and time | Events with times and places, triggering, shear | Very new, and one parameter setting shown |
| [Excursion-set theory][HP12] | Mass function, sizes, and clustering of clouds from turbulence and gravity | Statistics only |
| [Log-normal fractal cube][DL21] (spectral index −5/3), a common start for jet simulations | Cheap; right distribution and spectrum | All the failures in section 8 |
| [Multiplicative cascade with directional filters][RO20] | Log-normal *and* visibly filamentary, with the same spectrum | No causes, shells, or centres |
| [B×C][DU22] turbulence generator | Sheets and intermittency from warped noise, without simulation | Magnetic fields and currents, not density |

**In graphics.** A [student renderer][LL] models pillars as meshes and adds Perlin-noise haze. [Gaia Sky][GS] spreads flat particles for gas, dust, and glowing regions along spirals, with noise for size. Cloud systems for games [erode a coarse shape with noise][NU]. A short search found no graphics work that derives gas from star formation.

**What this suggests** (inference). Use two layers. *Events* decide where gas is, using ages and the formulas in section 11. *A cascade* textures what the events leave, with its direction set by the shell or arm it lies on. Section 7 describes how to evaluate a point; first move each event's centre back along its orbit and undo the shear. To keep bubbles from being perfect spheres, scale the radius in each direction by `(n_mean / n_direction)^(1/5)`, the dependence in formulas 2, 5, and 12.

## 11. Formulas by age

Symbols: `t6` age in Myr, `t3` in thousand years, `n` density in cm⁻³, `E51` energy in 10⁵¹ erg (1 for a supernova), `c_i` about 10 km/s, `dt6` time between supernovae in Myr.

| # | State | Formula | Valid | Source |
|---|---|---|---|---|
| 1 | Ionised region | `R_s = (3Q / (4π n² 2.7e-13))^(1/3)`; `R = R_s (1 + (7/4) sqrt(4/3) c_i t / R_s)^(4/7)`; inside `n_i = n (R_s/R)^(3/2)`; stalls at `R_s (8/3)^(2/3) (c_i/c_0)^(4/3)`, with `c_0` the speed of sound (or turbulence) outside | While the star lives | [Bisbas 2015][BB15], [Tremblin 2014][TR14] |
| 2 | Remnant, early | `R = 5.0 pc (E51/n)^(1/5) t3^(2/5)` | Until 3 | [Kim & Ostriker 2015][KO15] |
| 3 | Shell forms | `t_sf = 4.4e4 yr E51^0.22 n^-0.55`; `R_sf = 22.6 pc E51^0.29 n^-0.42` | One moment | [same][KO15] |
| 4 | Remnant, late | `R = R_sf (t/t_sf)^(2/7)` | Until about 10 km/s | [same][KO15] |
| 5 | Superbubble or wind, energy kept | `R = 52 pc (E51 / (dt6 n))^(1/5) t6^(3/5)` | Upper limit | [Kim 2017][KO17] |
| 6 | Superbubble or wind, energy lost | `R = 34 pc (p5 / (dt6 n))^(1/4) t6^(1/2)`, `p5` momentum per supernova in 10⁵ solar masses km/s, 1 to 3 | Likely case, to 40 Myr | [Kim 2017][KO17], [Lancaster 2021][LA21] |
| 7 | Shear | `s = abs(R dΩ/dR) t`; axial ratio `1 + s²/2 − s sqrt(1 + s²/4)`; angle to the direction of rotation `½ atan(2/s)` | Any age | Derived; at the Sun (flat curve, 27,5 km/s/kpc) the ratio is 0,76 at 10 Myr, 0,50 at 25, 0,27 at 50 |
| 8 | Planetary nebula | `R = 42 km/s × t`; `log S = −3.63 log R − 5.34` (S in erg cm⁻² s⁻¹ sr⁻¹, R in pc) | To 21.000 years | [Jacob 2013][JA13], [Frew 2016][FR16] |
| 9 | Spread of ln(density) | `σ² = ln(1 + b² M²)` | Turbulent gas | [Federrath 2010][FE10] |
| 10 | Swept shell | `n_shell / n = 1 / (1 − (1 − d)³)`, d thickness over radius | Until it breaks | Derived from conserved mass |
| 11 | Dust | `A_V = 5.3e-22 N_H`; blue 1,31 and red 0,79 times that | Milky Way dust | Derived from [Draine 2003][DR03] |
| 12 | Bubble of one star's wind | `R = 28 pc (M6 v2² / n)^(1/5) t6^(3/5)`, `M6` mass loss in 10⁻⁶ solar masses per year, `v2` wind speed in 2.000 km/s | Upper limit | [Pabst 2020][PB20] |
| 13 | Bow shock ahead of a moving star | `R0 = sqrt(Mdot v_w / (4π ρ v²))`; 0,7 pc for 10⁻⁷ solar masses per year at 2.000 km/s, star at 30 km/s, n 1 | While the wind blows | [Bow shock survey][BS26] |
| 14 | End of the ejecta phase | `R = 1.9 pc (M/n)^(1/3)`; `t = 423 yr E51^(-1/2) M^(5/6) n^(-1/3)`, `M` ejected solar masses | One moment | Derived; [Fraschetti 2010][FR10] |
| 15 | Pulsar bubble | `R = 1.1 pc P38^(1/5) E51^(3/10) (M/10)^(-1/2) t3^(6/5)`, `P38` power in 10³⁸ erg/s | First few thousand years | [Gaensler & Slane 2006][GS06] |
| 16 | Where swept gas came from | `r0 = ((r³ − (1−d)³ R³) / (1 − (1−d)³))^(1/3)`, for a point at radius r inside a shell | Until it breaks | Derived from conserved mass |

After 40 Myr no established formula exists. A stalled shell drifts, shears, and fills in; [60 Myr][BA11] is a fair lifetime in spirals, and longer in dwarfs.

## 12. The rules that matter most

Each rule says where it shows: **G** a whole galaxy from outside, **B** the band in the sky from inside a disc, **C** close to one cloud.

1. **Give every edge a cause and a hard side.** *C:* fall from full to nothing within a voxel (real: 0,002 pc) towards the star, and fade over parsecs away from it (inference). *B:* dark clouds have one crisp and one ragged side. *G:* dust lanes are sharp on the side where gas enters the arm.
2. **Build every nebula from its own events, in order.** Cloud, jets, light and wind, late winds, explosion, pulsar, neighbours: each acts on what the earlier ones left, with a handful of random values. *C:* a few large features carry the identity (about six plumes in a collapse, one wall, one open side); fine texture may be generated. *B:* neighbours of one age still differ. *G:* bubbles bulge towards thin gas.
3. **Build gas as swept shells, not blobs.** *C:* walls 10–30 % of the radius thick, rim 3–4 times deeper than the centre, centre dim but not empty. *B:* arcs tens of degrees wide. *G:* about 1.700 bubbles in a spiral disc, median radius 27 pc, a few of 200–550 pc.
4. **Put lane, glow, and blue stars in order of age.** *G:* dust lane, then pink 4–12 Myr downstream, then large open bubbles until 40 Myr. *B:* clouds with and without stars side by side. *C:* 75–90 % of a cloud's life is dark, and it is gone 1–5 Myr after massive stars appear.
5. **Make filaments long and continuous.** *G:* feathers 200–1.000 pc apart, 50 pc to over 1 kpc long. *B:* giant filaments 11–269 pc long and 1–40 pc wide. *C:* about 0,1 pc wide with real variation, holding 80 % of the dense gas; glowing threads are rippled sheets seen edge-on, so let the sheet draw them.
6. **Leave real voids.** Cold gas fills about 2 % of the volume but holds 25 % of the mass; warm gas between it is almost clear. *G:* face-on extinction 0,1 mag between arms, over 2 mag in lanes. *B:* clear windows next to opaque clouds. *C:* you can see through between the walls.
7. **Put small structures on the rims of large ones.** About 30 % of bubbles carry smaller ones. *G:* chains along arms. *B:* nearly all clouds near you lie on one or two shells. *C:* new clusters and pillars on the wall of the old cavity.
8. **Keep dust thin and glow thick.** *G, edge-on:* molecular layer 71–81 pc in scale height, atomic gas 230 pc full width, faint glow 1–1,8 kpc, threads 50–100 pc wide up to 2 kpc. *B:* the dark band is narrow and its nearest clouds rise highest.
9. **Let the nearest clouds draw the band.** *B:* the Aquila Rift begins [225 pc away, is 80 pc thick, and has A_V 3][AQ03], which spans about 20° (derived). So the band depends on where you stand, and needs true 3D clouds within about 1 kpc.
10. **Shine only on lit surfaces.** *C:* EM of 10³ to 10⁵ (derived) on the skin that faces the star, a shadow behind each knot, and an opening on the thin side. *B:* a few regions stand out over a glow of EM about 5. *G:* luminosity slope −1,73, so a few giants and very many faint points.
11. **Shear by age.** *G:* round when young, axial ratio 0,5 after 25–50 Myr, trailing; none in dwarfs. *B and C:* old shells become long walls that no longer point to a centre.
12. **Get colour from light and depth.** Emission is pink, greener near the hottest stars; reflection is blue; dust reddens (blue 1,31, red 0,79 of A_V). *C:* fresh shocks glow in blue-green oxygen and older ones in red hydrogen and sulphur; thin dust is brown, and black from A_V 5 or so (inference). *B:* stars redden towards an edge. *G:* lanes are brown, not grey.
13. **Give texture a direction.** *C:* fine striations along the magnetic field below A_V 2,7, dense ridges across it, at least 40 times more power (6 times the amplitude) across than along. *B:* fibres that share a direction over many degrees. *G:* along arm and shear.
14. **Draw sizes from steep laws.** Clouds −1,6 (inner) to −2,2 (outer) in mass, bubbles −2,2 to −2,9 in size, glowing regions −1,73 in light. *All distances:* few large, many small.
15. **Change the rules with the galaxy.** *G:* smooth rings in lenticulars, round holes and no thin lane in dwarfs below 120 km/s, filament bundles leaving a starburst, nothing or a small central disc in ellipticals.

Noise keeps one job: to vary, at low strength (a spread of about 0,5 in ln density inside cold gas), what these causes have already placed.

## 13. Open questions

1. How strongly does turbulence vary cold gas? The 3D map says 0,485; classic theory for fast turbulence says well above 1. The map's 2 pc grid may smooth it.
2. Does the 0,1 pc filament width exist? Two groups disagree.
3. What does a shell look like between 40 Myr and its end? Only simulations of single objects exist.
4. How often do shells bead and how often do they stay smooth? It depends on a magnetic field that no galaxy survey gives.
5. Which part of the web between arms comes from gravity and which from feedback? The spacing suits gravity, the voids suit feedback, and the source paper leaves it open.
6. How many plumes does a collapsing star throw out? Cas A shows about six, and nobody knows why not dozens.
7. How much brighter than real light the game must show a nebula was not studied. True surface brightness is very low.

## Not verified

The share of remnants with each kind of asymmetry was not found. The Magnor & Hanson paper on rendering reflection nebulae (2005) could not be opened. The 10 km/s for the speed of sound in ionised gas is textbook knowledge without a link here.

[AH06]: https://arxiv.org/abs/astro-ph/0511035
[AL13]: https://arxiv.org/abs/1210.5524
[AL20]: https://arxiv.org/abs/2001.08748
[AN14]: https://arxiv.org/abs/1312.6202
[AQ03]: https://arxiv.org/abs/astro-ph/0303099
[AR19]: https://arxiv.org/abs/1810.00721
[B68]: https://www.eso.org/public/news/eso0102/
[BA11]: https://arxiv.org/abs/1008.1845
[BA25]: https://arxiv.org/abs/2510.13629
[BB15]: https://arxiv.org/abs/1507.05621
[BD10]: https://arxiv.org/abs/1003.3030
[BI11]: https://arxiv.org/abs/1105.3727
[BI21]: https://arxiv.org/abs/2109.09763
[BL16]: https://arxiv.org/abs/1511.03660
[BL25]: https://arxiv.org/abs/2512.11103
[BO24]: https://arxiv.org/abs/2401.16648
[BR00]: https://arxiv.org/abs/astro-ph/0009376
[BS26]: https://arxiv.org/abs/2610.24276
[CA24]: https://arxiv.org/abs/2412.07738
[CAS]: https://science.nasa.gov/missions/hubble/cassiopeia-a-the-colorful-aftermath-of-a-violent-stellar-death/
[CH20]: https://arxiv.org/abs/1911.03479
[CL14]: https://arxiv.org/abs/1312.1338
[CO04]: https://arxiv.org/abs/astro-ph/0401056
[CO10]: https://arxiv.org/abs/0908.0272
[CRB]: https://science.nasa.gov/asset/hubble/a-giant-hubble-mosaic-of-the-crab-nebula/
[DA04]: https://arxiv.org/abs/astro-ph/0402472
[DA11]: https://arxiv.org/abs/1012.5363
[DC20]: https://arxiv.org/abs/2009.11694
[DL21]: https://arxiv.org/abs/2109.15234
[DM23]: https://arxiv.org/abs/2301.02775
[DO00]: https://arxiv.org/abs/astro-ph/0007361
[DR03]: https://arxiv.org/abs/astro-ph/0304489
[DU22]: https://arxiv.org/abs/2207.03373
[DV22]: https://arxiv.org/abs/2203.01358
[DW07]: https://arxiv.org/abs/0706.1049
[EG09]: https://arxiv.org/abs/0904.3121
[EL01]: https://arxiv.org/abs/astro-ph/0010578
[EP18]: https://arxiv.org/abs/1809.03863
[FA08]: https://arxiv.org/abs/0808.2712
[FE01]: https://arxiv.org/abs/astro-ph/0106359
[FE10]: https://arxiv.org/abs/0905.1060
[FE18]: https://arxiv.org/abs/1809.01713
[FG06]: https://arxiv.org/abs/astro-ph/0510624
[FO26]: https://arxiv.org/abs/2508.05151
[FR10]: https://arxiv.org/abs/1002.5048
[FR16]: https://arxiv.org/abs/1504.01534
[FRK]: https://arxiv.org/abs/1402.3553
[GR19]: https://arxiv.org/abs/1907.02638
[GS]: https://gaia.ari.uni-heidelberg.de/gaiasky/docs/master/Procedural-galaxies.html
[GS06]: https://arxiv.org/abs/astro-ph/0601081
[HA09]: https://arxiv.org/abs/0901.0941
[HB23]: https://arxiv.org/abs/2308.16732
[HE05]: https://arxiv.org/abs/astro-ph/0504221
[HH09]: https://arxiv.org/abs/0910.2804
[HH24]: https://arxiv.org/abs/2301.01813
[HO06]: https://arxiv.org/abs/astro-ph/0603805
[HP12]: https://arxiv.org/abs/1111.2863
[HS97]: https://arxiv.org/abs/astro-ph/9709197
[HS99]: https://arxiv.org/abs/astro-ph/9902061
[JA13]: https://arxiv.org/abs/1307.6189
[KA09]: https://arxiv.org/abs/0911.5648
[KA22]: https://arxiv.org/abs/2202.04711
[KC23]: https://arxiv.org/abs/2211.13293
[KO15]: https://arxiv.org/abs/1410.1537
[KO17]: https://arxiv.org/abs/1610.03092
[KR13]: https://arxiv.org/abs/1207.7231
[KR14]: https://arxiv.org/abs/1405.0037
[KW14]: https://arxiv.org/abs/1403.2246
[LA05]: https://arxiv.org/abs/astro-ph/0412040
[LA21]: https://arxiv.org/abs/2104.07691
[LE25]: https://arxiv.org/abs/2505.13671
[LF18]: https://arxiv.org/abs/1804.00024
[LL]: https://dl.photoprism.app/docs/research/Rendering%20a%20Nebula.pdf
[LV06]: https://arxiv.org/abs/astro-ph/0606761
[MA00]: https://arxiv.org/abs/astro-ph/0002073
[MA03]: https://arxiv.org/abs/astro-ph/0212396
[MB05]: https://arxiv.org/abs/astro-ph/0504295
[MD16]: https://arxiv.org/abs/1605.08360
[MD17]: https://arxiv.org/abs/1610.05918
[MD23]: https://arxiv.org/abs/2305.17324
[ME15]: https://arxiv.org/abs/1508.03347
[ME23]: https://arxiv.org/abs/2212.06434
[MER]: https://science.nasa.gov/image-article/apod-2007-june-11-the-merope-reflection-nebula/
[MF13]: https://arxiv.org/abs/1306.2310
[MF15]: https://arxiv.org/abs/1501.07283
[MG03]: https://arxiv.org/abs/astro-ph/0311099
[MI14]: https://arxiv.org/abs/1502.00224
[MK15]: https://arxiv.org/abs/1410.0019
[ML15]: https://arxiv.org/abs/1504.03323
[MO00]: https://arxiv.org/abs/astro-ph/0003053
[MP07]: https://arxiv.org/abs/astro-ph/0703317
[MT06]: https://arxiv.org/abs/astro-ph/0607008
[MX05]: https://arxiv.org/abs/astro-ph/0509887
[MZ15]: https://arxiv.org/abs/1409.4425
[N44]: https://www.eso.org/public/news/eso0332/
[NT11]: https://arxiv.org/abs/1011.5751
[NT17]: https://arxiv.org/abs/1701.03696
[NU]: https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-NubisEvolved-NoVideos.pdf
[OC97]: https://arxiv.org/abs/astro-ph/9703104
[OR21]: https://arxiv.org/abs/2009.01789
[OR25]: https://arxiv.org/abs/2503.00130
[PA02]: https://arxiv.org/abs/astro-ph/0203436
[PA17]: https://arxiv.org/abs/1611.07532
[PB20]: https://arxiv.org/abs/2005.03917
[PE20]: https://arxiv.org/abs/1905.04158
[PF05]: https://arxiv.org/abs/astro-ph/0507330
[PF09]: https://arxiv.org/abs/0906.3493
[PK14]: https://arxiv.org/abs/1405.4029
[PL16]: https://arxiv.org/abs/1502.04123
[PLE]: https://science.nasa.gov/image-article/apod-2009-october-14-pleiades-and-stardust/
[PO20]: https://arxiv.org/abs/2006.01735
[RA20]: https://arxiv.org/abs/2004.09567
[RI16]: https://arxiv.org/abs/1602.02791
[RO19]: https://arxiv.org/abs/1905.11492
[RO20]: https://arxiv.org/abs/2007.08206
[RO21]: https://arxiv.org/abs/2009.03438
[SA22]: https://arxiv.org/abs/2111.09362
[SH26]: https://arxiv.org/abs/2607.15352
[SI12]: https://arxiv.org/abs/1201.6357
[SM15]: https://arxiv.org/abs/1504.02232
[ST23]: https://arxiv.org/abs/2305.17172
[TA12]: https://arxiv.org/abs/1111.1522
[TB12]: https://arxiv.org/abs/1207.6400
[TH23]: https://arxiv.org/abs/2301.00881
[TR14]: https://arxiv.org/abs/1406.1801
[TR22]: https://arxiv.org/abs/2206.04074
[VEI]: https://science.nasa.gov/asset/hubble/the-veil-nebula-ngc-6960/
[VI02]: https://arxiv.org/abs/astro-ph/0208323
[VI26]: https://arxiv.org/abs/2602.03672
[VM12]: https://arxiv.org/abs/1209.4496
[VU24]: https://arxiv.org/abs/2403.05215
[WA23]: https://arxiv.org/abs/2212.00811
[WC00]: https://arxiv.org/abs/astro-ph/0005105
[WE23]: https://arxiv.org/abs/2308.09027
[WK96]: https://arxiv.org/abs/astro-ph/9608113
[YO11]: https://arxiv.org/abs/1102.4633
[ZC18]: https://arxiv.org/abs/1807.06603
[ZO26]: https://arxiv.org/abs/2609.05548
[ZU18]: https://arxiv.org/abs/1712.09655
[ZU21]: https://arxiv.org/abs/2109.09765
[ZU22]: https://arxiv.org/abs/2201.05124
