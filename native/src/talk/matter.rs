//! What things are made of, as far as sound is concerned: how much of it they
//! swallow and scatter, and how heavy they are. The absorption is what has been
//! measured in reverberation rooms and is printed in any handbook, by octaves
//! from 63 to 8000 Hz.

use super::dsp::{BANDS, Bands, CENTRES};

pub(crate) struct Matter {
    pub absorbs: Bands,
    // The part of an echo that goes everywhere instead of like off a mirror.
    pub scatters: f32,
    // Kilograms for each cubic metre, and the most that stands in a square metre
    // of wall. A door of steel is two sheets with air between.
    density: f32,
    heaviest: f32,
}

const fn matter(absorbs: Bands, scatters: f32, density: f32, heaviest: f32) -> Matter {
    Matter {
        absorbs,
        scatters,
        density,
        heaviest,
    }
}

pub(crate) const CONCRETE: u8 = 0;
pub(crate) const SKY: u8 = 1;
pub(crate) const WATER: u8 = 2;
const DARK: u8 = 3;
const ROCK: u8 = 4;
const BRICK: u8 = 5;
const PLASTER: u8 = 6;
const TILE: u8 = 7;
const METAL: u8 = 8;
pub(crate) const WOOD: u8 = 9;
const GLASS: u8 = 10;
const CARPET: u8 = 11;
const CEILING: u8 = 12;
const DIRT: u8 = 13;
const GRASS: u8 = 14;
const GRAVEL: u8 = 15;
const SNOW: u8 = 16;
const LEAVES: u8 = 17;
const CLOTH: u8 = 18;
const PLASTIC: u8 = 19;
const RUBBER: u8 = 20;
const PAPER: u8 = 21;
const ASPHALT: u8 = 22;
const PANEL: u8 = 23;

static MATTER: [Matter; 24] = [
    // concrete
    matter(
        [0.01, 0.01, 0.02, 0.03, 0.04, 0.05, 0.06, 0.08],
        0.12,
        2300.0,
        2000.0,
    ),
    // Nothing comes back from the open sky.
    matter([1.0; 8], 0.0, 0.0, 0.0),
    // water
    matter(
        [0.01, 0.01, 0.01, 0.01, 0.015, 0.02, 0.025, 0.03],
        0.1,
        1000.0,
        2000.0,
    ),
    // Black faces stand for places that go on in the dark.
    // dark
    matter(
        [0.7, 0.7, 0.75, 0.8, 0.8, 0.8, 0.85, 0.9],
        0.5,
        2300.0,
        2000.0,
    ),
    // rock
    matter(
        [0.02, 0.02, 0.03, 0.04, 0.05, 0.06, 0.07, 0.09],
        0.5,
        2600.0,
        4000.0,
    ),
    // brick
    matter(
        [0.02, 0.03, 0.03, 0.03, 0.04, 0.05, 0.07, 0.08],
        0.2,
        1800.0,
        1200.0,
    ),
    // plaster
    matter(
        [0.10, 0.10, 0.06, 0.05, 0.04, 0.04, 0.05, 0.06],
        0.12,
        1200.0,
        120.0,
    ),
    // tile
    matter(
        [0.01, 0.01, 0.01, 0.01, 0.01, 0.02, 0.02, 0.03],
        0.1,
        2000.0,
        600.0,
    ),
    // metal
    matter(
        [0.12, 0.10, 0.08, 0.06, 0.05, 0.05, 0.05, 0.06],
        0.2,
        7800.0,
        40.0,
    ),
    // wood
    matter(
        [0.18, 0.15, 0.11, 0.10, 0.07, 0.06, 0.07, 0.08],
        0.2,
        600.0,
        45.0,
    ),
    // glass
    matter(
        [0.25, 0.18, 0.06, 0.04, 0.03, 0.02, 0.02, 0.02],
        0.05,
        2500.0,
        20.0,
    ),
    // carpet
    matter(
        [0.02, 0.02, 0.06, 0.14, 0.37, 0.60, 0.65, 0.65],
        0.2,
        1500.0,
        300.0,
    ),
    // Hanging tiles of mineral wool, the usual ones in an office.
    // ceiling
    matter(
        [0.35, 0.45, 0.50, 0.60, 0.70, 0.75, 0.70, 0.65],
        0.3,
        300.0,
        6.0,
    ),
    // dirt
    matter(
        [0.10, 0.15, 0.25, 0.40, 0.55, 0.60, 0.60, 0.60],
        0.6,
        1600.0,
        4000.0,
    ),
    // grass
    matter(
        [0.08, 0.11, 0.26, 0.60, 0.69, 0.92, 0.95, 0.95],
        0.7,
        1500.0,
        4000.0,
    ),
    // gravel
    matter(
        [0.15, 0.25, 0.60, 0.65, 0.70, 0.75, 0.80, 0.80],
        0.7,
        1700.0,
        4000.0,
    ),
    // snow
    matter(
        [0.30, 0.45, 0.75, 0.90, 0.95, 0.95, 0.95, 0.95],
        0.7,
        300.0,
        1000.0,
    ),
    // leaves
    matter(
        [0.05, 0.10, 0.12, 0.16, 0.25, 0.40, 0.55, 0.60],
        0.9,
        20.0,
        4.0,
    ),
    // cloth
    matter(
        [0.15, 0.28, 0.40, 0.55, 0.65, 0.70, 0.70, 0.70],
        0.5,
        100.0,
        10.0,
    ),
    // plastic
    matter(
        [0.08, 0.08, 0.07, 0.06, 0.05, 0.05, 0.05, 0.06],
        0.3,
        1000.0,
        12.0,
    ),
    // rubber
    matter(
        [0.02, 0.04, 0.05, 0.08, 0.10, 0.08, 0.08, 0.08],
        0.3,
        1200.0,
        60.0,
    ),
    // paper
    matter(
        [0.08, 0.10, 0.14, 0.16, 0.18, 0.20, 0.20, 0.22],
        0.5,
        200.0,
        15.0,
    ),
    // asphalt
    matter(
        [0.02, 0.02, 0.03, 0.03, 0.03, 0.04, 0.06, 0.10],
        0.3,
        2200.0,
        3000.0,
    ),
    // Boards on a frame give way at the bottom.
    // panel
    matter(
        [0.30, 0.29, 0.10, 0.05, 0.04, 0.07, 0.09, 0.10],
        0.12,
        750.0,
        25.0,
    ),
];

pub(crate) fn of(index: u8) -> &'static Matter {
    MATTER.get(usize::from(index)).unwrap_or(&MATTER[0])
}

impl Matter {
    // How much of a sound comes through so many metres of it, as pressure. The
    // mass law of building acoustics for sound from all sides.
    pub fn passes(&self, metres: f32) -> Bands {
        let mass = (self.density * metres).min(self.heaviest).max(0.05);
        CENTRES.map(|frequency| {
            let loss = 20.0 * (mass * frequency).log10() - 47.0;
            10f32.powf(-loss.max(0.0) / 20.0)
        })
    }

    // How many decibels of a radio's waves stay in so many metres of it.
    pub fn shields(&self, metres: f32) -> f32 {
        let mass = (self.density * metres).min(self.heaviest);
        let metal = if self.density > 5000.0 { 14.0 } else { 0.0 };
        (0.02 * mass + metal).min(25.0)
    }
}

// The words the game's makers use for surfaces, and parts of texture names.
const WORDS: [(&str, u8); 104] = [
    ("skybox", SKY),
    ("toolsblack", DARK),
    ("water", WATER),
    ("slime", WATER),
    ("ceiling_tile", CEILING),
    ("ceilingtile", CEILING),
    ("acoustic", CEILING),
    ("chainlink", METAL),
    ("metal", METAL),
    ("solidmetal", METAL),
    ("steel", METAL),
    ("iron", METAL),
    ("copper", METAL),
    ("alumin", METAL),
    ("canister", METAL),
    ("barrel", METAL),
    ("grate", METAL),
    ("vent", METAL),
    ("weapon", METAL),
    ("gunship", METAL),
    ("strider", METAL),
    ("popcan", METAL),
    ("paintcan", METAL),
    ("crowbar", METAL),
    ("ladder", METAL),
    ("roller", METAL),
    ("computer", METAL),
    ("glassbottle", GLASS),
    ("glass", GLASS),
    ("window", GLASS),
    ("bottle", GLASS),
    ("porcelain", TILE),
    ("combine_glass", GLASS),
    ("pottery", TILE),
    ("tile", TILE),
    ("ceramic", TILE),
    ("marble", TILE),
    ("granite", TILE),
    ("linoleum", PLASTIC),
    ("wood", WOOD),
    ("plywood", WOOD),
    ("parquet", WOOD),
    ("timber", WOOD),
    ("plank", WOOD),
    ("furniture", WOOD),
    ("crate", WOOD),
    ("log", WOOD),
    ("carpet", CARPET),
    ("rug", CARPET),
    ("cloth", CLOTH),
    ("fabric", CLOTH),
    ("curtain", CLOTH),
    ("mattress", CLOTH),
    ("upholst", CLOTH),
    ("couch", CLOTH),
    ("sofa", CLOTH),
    ("flesh", CLOTH),
    ("body", CLOTH),
    ("player", CLOTH),
    ("watermelon", CLOTH),
    ("foam", CLOTH),
    ("insulation", CLOTH),
    ("grass", GRASS),
    ("moss", GRASS),
    ("foliage", LEAVES),
    ("leaves", LEAVES),
    ("bush", LEAVES),
    ("gravel", GRAVEL),
    ("ballast", GRAVEL),
    ("rubble", GRAVEL),
    ("sand", GRAVEL),
    ("antlionsand", GRAVEL),
    ("snow", SNOW),
    ("ice", TILE),
    ("dirt", DIRT),
    ("mud", DIRT),
    ("soil", DIRT),
    ("quicksand", DIRT),
    ("ground", DIRT),
    ("forest", DIRT),
    ("asphalt", ASPHALT),
    ("road", ASPHALT),
    ("tarmac", ASPHALT),
    ("rock", ROCK),
    ("boulder", ROCK),
    ("stone", ROCK),
    ("cliff", ROCK),
    ("cave", ROCK),
    ("brick", BRICK),
    ("cinder", BRICK),
    ("plasterwall", PLASTER),
    ("plaster", PLASTER),
    ("wallpaper", PANEL),
    ("drywall", PANEL),
    ("sheetrock", PANEL),
    ("panel", PANEL),
    ("rubber", RUBBER),
    ("tire", RUBBER),
    ("jeeptire", RUBBER),
    ("plastic", PLASTIC),
    ("cardboard", PAPER),
    ("paper", PAPER),
    ("book", PAPER),
    ("concrete", CONCRETE),
];

fn exact(word: &str) -> Option<u8> {
    let found = WORDS.iter().find(|(name, _)| *name == word);
    found.map(|&(_, matter)| matter)
}

fn within(text: &str) -> Option<u8> {
    let found = WORDS.iter().find(|(name, _)| text.contains(name));
    found.map(|&(_, matter)| matter)
}

// From the game's word for the surface if it has one, or else from the texture.
pub(crate) fn guess(surface: Option<&str>, texture: &str) -> u8 {
    let texture = texture.to_ascii_lowercase();
    if texture.contains("skybox") {
        return SKY;
    }
    if texture.starts_with("tools/") {
        return within(&texture).unwrap_or(CONCRETE);
    }
    let surface = surface.map(str::to_ascii_lowercase);
    let surface = surface.as_deref().filter(|word| *word != "default");
    // What the texture says outright is closer than a word that only decides
    // how steps sound.
    for (word, matter) in [
        ("ceiling_0", CEILING),
        ("plaster", PLASTER),
        ("brick", BRICK),
    ] {
        if texture.contains(word) && !matches!(surface.and_then(exact), Some(METAL | WOOD)) {
            return matter;
        }
    }
    surface
        .and_then(|word| exact(word).or_else(|| within(word)))
        .or_else(|| within(&texture))
        .unwrap_or(CONCRETE)
}

// How much of a sound the air itself swallows over so many metres, as pressure:
// ISO 9613-1 at 15 degrees and 70 percent humidity, in decibels a kilometre.
pub(crate) fn air(metres: f32) -> Bands {
    const LOSS: Bands = [0.1, 0.4, 1.1, 2.3, 4.1, 8.7, 26.6, 95.0];
    std::array::from_fn(|i| 10f32.powf(-LOSS[i] * metres / 20_000.0))
}

const _: () = assert!(BANDS == 8);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_are_told_apart() {
        for (surface, texture, wanted) in [
            (Some("concrete"), "concrete/oldconcrete_034", CONCRETE),
            (None, "wood/woodplanks_006", WOOD),
            (Some("Metal"), "metal/oldmetaldoor_002", METAL),
            (Some("concrete"), "brick/oldbrick_008", BRICK),
            (Some("default"), "nature/dirt_001", DIRT),
            (None, "tools/toolsskybox", SKY),
            (None, "tools/toolsnodraw", CONCRETE),
            (Some("Wood_Furniture"), "props/desk", WOOD),
            (Some("metal"), "metal/ceiling_001b", METAL),
            (Some("glass"), "", GLASS),
            (Some("something new"), "thing/odd", CONCRETE),
        ] {
            assert_eq!(guess(surface, texture), wanted, "{texture}");
        }
        assert!((of(200).density - of(CONCRETE).density).abs() < 1.0);
    }

    #[test]
    fn heavier_walls_let_less_through() {
        let loss = |matter: u8, metres: f32| -20.0 * of(matter).passes(metres)[3].log10();
        // Close to what is measured at 500 Hz.
        assert!((55.0..70.0).contains(&loss(CONCRETE, 0.2)));
        assert!((25.0..38.0).contains(&loss(WOOD, 0.04)));
        assert!((28.0..40.0).contains(&loss(METAL, 0.1)));
        assert!((22.0..34.0).contains(&loss(GLASS, 0.05)));
        assert!(loss(LEAVES, 0.5) < 25.0);
        assert_eq!(loss(METAL, 0.1), loss(METAL, 0.5));
    }

    #[test]
    fn far_sounds_are_dull() {
        let far = air(200.0);
        assert!(far[2] > 0.95 && far[7] < 0.15);
    }
}
