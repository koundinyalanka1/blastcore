//! Cartridges that need hardware their ROM does not announce, looked up by
//! the CRC-32 of the ROM (without a copier header). The data is the Genesis
//! Plus GX game database (`cart_hw/sms_cart.c`): console, region, mapper or
//! on-board chip, YM2413 soundtrack, 3-D glasses and the controller port 1
//! peripheral. `MORE_CARTS` adds the ones that database lacks.

use super::Device;

/// Console the cartridge runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
    MasterSystem,
    MasterSystem2,
    MarkIII,
    /// Master System cartridges for the Mega Drive's compatibility mode.
    MegaDrive,
    GameGear,
    /// Game Gear cartridge that switches the console to Master System mode.
    GameGearSms,
    Sg1000,
    /// SG-1000 II (Taiwanese clones): 2 KiB of work RAM.
    Sg1000II,
    /// SG-1000 II with the 8 KiB RAM adapter (type B) at $C000.
    Sg1000IIRam,
}

/// How a cartridge banks its ROM into $0000-$BFFF (GPGX `MAPPER_*`). The
/// Korean, MSX and multi-game boards come from the database only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mapper {
    /// ROM of up to 48 KiB, mirrored in 1 KiB pages.
    None,
    /// Sega 315-5235: registers $FFFC-$FFFF, 16 KiB pages, cartridge RAM.
    Sega,
    /// The Sega mapper without the bank shift of $FFFC bits 0-1.
    SegaX,
    /// Codemasters: registers $0000, $4000 and $8000.
    Codemasters,
    /// 16 KiB page at $8000 from writes to $A000.
    Korea16kV1,
    /// 16 KiB pages from writes to $4000 and $8000, and the Sega registers.
    Korea16kV2,
    /// 16 KiB page at $8000 from writes to $8000-$BFFF.
    Msx16k,
    /// 4-Pak All Action: registers $3FFE, $7FFF and $BFFF.
    Multi16k,
    /// Multi-game: $FFFE selects one 32 KiB or two 16 KiB pages.
    Multi2x16kV1,
    /// Multi-game: $BFFC selects one 32 KiB or two 16 KiB pages.
    Multi2x16kV2,
    /// Multi-game: a 32 KiB base from $BFE5 and 16 KiB pages within it.
    Multi16k32kV1,
    /// Multi-game: a 32 KiB base from $FFF0 and 16 KiB pages within it.
    Multi16k32kV2,
    /// Zemina 4-in-1: $0000 selects a 32 KiB page at $4000.
    Zemina16k32k,
    /// Hwasung 2-in-1: $2000 selects a 32 KiB page at $4000.
    Hwasung,
    /// 8 KiB pages from $4000, $6000, $8000 and $A000, whose reads can be
    /// bit-reversed (Janggun-ui Adeul).
    Korea8k,
    /// MSX ASCII 8 KiB: registers $0000-$0003.
    Msx8k,
    /// MSX 8 KiB with the ROM's last 8 KiB page at $0000 (Nemesis).
    Nemesis,
    /// Multi-game: 8 KiB pages from writes to $0000-$03FF.
    Multi8k,
    /// Multi-game: four 8 KiB pages from one write to $2000.
    Multi4x8k,
    /// Zemina: four 8 KiB pages from one write to $8000.
    Zemina4x8k,
    /// Multi-game: a 32 KiB page from writes to $2000.
    Multi32k,
    /// Multi-game: 32 KiB and 16 KiB modes from $FFF3 and $FFFC.
    Multi32k16k,
    /// Hi-Com: a 32 KiB page from writes to $FFFF.
    Hicom,
}

/// Cartridge board: mapper, extra RAM or on-board chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Board {
    Sega,
    NoMapper,
    Codemasters,
    /// 2 KiB of RAM at $8000-$BFFF, mirrored (Othello).
    Ram2K,
    /// 8 KiB of RAM at $8000-$BFFF, mirrored (The Castle).
    Ram8K,
    /// 8 KiB of RAM at $2000-$3FFF (RAM adapter type A).
    Ram8KLow,
    /// 93C46 serial EEPROM (Game Gear sports games).
    Eeprom,
    /// Terebi Oekaki drawing tablet.
    Terebi,
    /// A Korean, MSX or multi-game mapper.
    Mapper(Mapper),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    Japan,
    Usa,
    Europe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cart {
    pub console: Console,
    pub board: Board,
    pub region: Region,
    pub fm: bool,
    pub glasses: bool,
    pub device: Option<Device>,
    /// Starts with the Z80's IX at `$FFFF`: at power-on it holds anything,
    /// and this cartridge's loader gets through only if it is high.
    pub high_ix: bool,
}

/// The database entry for a ROM's CRC-32.
pub(crate) fn find(crc: u32) -> Option<Cart> {
    let entry = |t: &[(u32, u16)]| Some(t[t.binary_search_by_key(&crc, |c| c.0).ok()?].1);
    let f = entry(CARTS).or_else(|| entry(MORE_CARTS))?;
    Some(Cart {
        console: [
            Console::MasterSystem,
            Console::MasterSystem2,
            Console::MarkIII,
            Console::MegaDrive,
            Console::GameGear,
            Console::GameGearSms,
            Console::Sg1000,
            Console::Sg1000II,
            Console::Sg1000IIRam,
        ][(f >> 2 & 15) as usize],
        board: match f >> 6 & 31 {
            b @ 0..8 => [
                Board::Sega,
                Board::NoMapper,
                Board::Codemasters,
                Board::Ram2K,
                Board::Ram8K,
                Board::Ram8KLow,
                Board::Eeprom,
                Board::Terebi,
            ][b as usize],
            b => Board::Mapper(MAPPERS[b as usize - 8]),
        },
        region: [Region::Usa, Region::Japan, Region::Europe][(f & 3) as usize],
        fm: f & FM != 0,
        glasses: f & GLASSES != 0,
        device: [
            None,
            Some(Device::Phaser),
            Some(Device::Paddle),
            Some(Device::SportsPad),
            Some(Device::GraphicBoard),
            Some(Device::MasterTap),
        ][(f >> 13 & 7) as usize],
        high_ix: crc == 0x2346_5dfb,
    })
}

/// The mappers of board codes 8 and up.
const MAPPERS: [Mapper; 20] = [
    Mapper::SegaX,
    Mapper::Korea16kV1,
    Mapper::Korea16kV2,
    Mapper::Msx16k,
    Mapper::Multi16k,
    Mapper::Multi2x16kV1,
    Mapper::Multi2x16kV2,
    Mapper::Multi16k32kV1,
    Mapper::Multi16k32kV2,
    Mapper::Zemina16k32k,
    Mapper::Hwasung,
    Mapper::Korea8k,
    Mapper::Msx8k,
    Mapper::Nemesis,
    Mapper::Multi8k,
    Mapper::Multi4x8k,
    Mapper::Zemina4x8k,
    Mapper::Multi32k,
    Mapper::Multi32k16k,
    Mapper::Hicom,
];

// Region, bits 0-1.
const USA: u16 = 0;
const JAPAN: u16 = 1;
const EUROPE: u16 = 2;
// Console, bits 2-5.
const SMS: u16 = 0 << 2;
const SMS2: u16 = 1 << 2;
const MARK3: u16 = 2 << 2;
const MD: u16 = 3 << 2;
const GG: u16 = 4 << 2;
const GG_SMS: u16 = 5 << 2;
const SG: u16 = 6 << 2;
const SG2: u16 = 7 << 2;
const SG2_RAM: u16 = 8 << 2;
// Board, bits 6-10.
const SEGA: u16 = 0 << 6;
const NO_MAPPER: u16 = 1 << 6;
const CODEMASTERS: u16 = 2 << 6;
const RAM_2K: u16 = 3 << 6;
const RAM_8K: u16 = 4 << 6;
const RAM_8K_LOW: u16 = 5 << 6;
const EEPROM: u16 = 6 << 6;
const TEREBI: u16 = 7 << 6;
const SEGA_X: u16 = 8 << 6;
const KOREA_16K_V1: u16 = 9 << 6;
const KOREA_16K_V2: u16 = 10 << 6;
const MSX_16K: u16 = 11 << 6;
const MULTI_16K: u16 = 12 << 6;
const MULTI_2X16K_V1: u16 = 13 << 6;
const MULTI_2X16K_V2: u16 = 14 << 6;
const MULTI_16K_32K_V1: u16 = 15 << 6;
const MULTI_16K_32K_V2: u16 = 16 << 6;
const ZEMINA_16K_32K: u16 = 17 << 6;
const HWASUNG: u16 = 18 << 6;
const KOREA_8K: u16 = 19 << 6;
const MSX_8K: u16 = 20 << 6;
const MSX_8K_NEMESIS: u16 = 21 << 6;
const MULTI_8K: u16 = 22 << 6;
const MULTI_4X8K: u16 = 23 << 6;
const ZEMINA_4X8K: u16 = 24 << 6;
const MULTI_32K: u16 = 25 << 6;
const MULTI_32K_16K: u16 = 26 << 6;
const HICOM: u16 = 27 << 6;
const FM: u16 = 1 << 11;
const GLASSES: u16 = 1 << 12;
// Port 1 peripheral, bits 13-15.
const PHASER: u16 = 1 << 13;
const PADDLE: u16 = 2 << 13;
const SPORTS_PAD: u16 = 3 << 13;
const GRAPHIC_BOARD: u16 = 4 << 13;
const MASTER_TAP: u16 = 5 << 13;

/// CRC-32 and traits, sorted by CRC.
#[rustfmt::skip]
const CARTS: &[(u32, u16)] = &[
    (0x0047b615, EUROPE | SMS2 | SEGA), // Predator2
    (0x00e9809f, JAPAN | SMS | HICOM), // Hi-Com 8-in-1 The Best Game Collection (Vol. 3) (KR)
    (0x01a2d595, USA | GG_SMS | KOREA_16K_V2), // Street Battle [Proto] [SMS-GG] (US)
    (0x01d67c0b, USA | SMS | SEGA | FM), // Mônica no Castelo do Dragão (BR)
    (0x01eab89d, USA | GG_SMS | SEGA), // Out Run Europa [SMS-GG]
    (0x05ea5353, JAPAN | SMS | SEGA | FM), // Kenseiden (J)
    (0x06965ed9, JAPAN | SMS | MSX_8K), // F-1 Spirit - The way to Formula-1 (KR)
    (0x07301f83, JAPAN | MD | SEGA | FM), // Phantasy Star [Megadrive] (J)
    (0x08bf3de3, JAPAN | MARK3 | NO_MAPPER), // Alibaba and 40 Thieves (KR)
    (0x092f29d6, JAPAN | SG | RAM_8K), // The Castle (J)
    (0x0a77fa5e, JAPAN | SMS | MSX_8K), // Nemesis 2 (KR)
    (0x0c6fac4e, USA | SMS | SEGA | FM), // Shinobi
    (0x0ca95637, USA | SMS | SEGA | PHASER), // Laser Ghost
    (0x0cb7e21f, USA | SMS | SEGA | SPORTS_PAD), // Great Ice Hockey
    (0x0cde0938, JAPAN | SMS | MULTI_8K), // Super Game World 30 Hap [v0] (KR)
    (0x0e333b6e, USA | SMS | SEGA | FM), // Miracle Warriors - Seal of The Dark Lord
    (0x10dbbef4, USA | GG_SMS | SEGA), // Super Kick Off [SMS-GG]
    (0x11645549, JAPAN | SMS | SEGA | FM), // Solomon no Kagi - Oujo Rihita no Namida
    (0x143ab50b, USA | SMS2 | NO_MAPPER | MASTER_TAP), // BOom (v1.1)
    (0x152f0dcc, USA | GG | CODEMASTERS), // Drop Zone
    (0x156948f9, JAPAN | SMS | SEGA | FM | GLASSES), // Space Harrier 3-D (J)
    (0x1575581d, EUROPE | SMS2 | SEGA), // Shadow of the Beast
    (0x16f240d3, JAPAN | SG2 | RAM_8K_LOW), // Adventure Island [DahJee] (TW)
    (0x1890f407, USA | SMS | SEGA | FM), // Game Box Série Esportes Radicais (BR)
    (0x18fb98a3, JAPAN | SMS | KOREA_16K_V1), // Jang Pung 3 (KR)
    (0x192949d5, JAPAN | SMS | KOREA_8K), // Janggun-ui Adeul (KR)
    (0x1a390b93, USA | SMS | SEGA | FM), // Tennis Ace
    (0x1b10a951, EUROPE | SMS2 | SEGA), // Bram Stoker's Dracula
    (0x1b3e032e, JAPAN | SMS | HWASUNG), // 2 Hap in 1 (Moai-ui bomul, David-2) (KR)
    (0x1b8956d1, JAPAN | SMS | MULTI_32K_16K), // Super Game 150 (KR)
    (0x1c951f8e, USA | SMS | SEGA | FM), // After Burner
    (0x1cbb7bf1, EUROPE | SMS2 | SEGA), // Battlemaniacs (BR)
    (0x1d1a0ca3, JAPAN | SG2 | RAM_2K), // Othello (TW)
    (0x1d93246e, USA | GG_SMS | SEGA), // Olympic Gold [A][SMS-GG]
    (0x205caae8, USA | SMS | SEGA | PHASER), // Operation Wolf
    (0x21a21352, JAPAN | SMS | SEGA | FM), // Maou Golvellius [Proto]
    (0x223397a1, JAPAN | SG2 | RAM_8K_LOW), // King's Valley (TW)
    (0x22cca9bb, USA | SMS | SEGA | FM), // Turma da Mônica em: O Resgate (BR)
    (0x2306aaf4, USA | GG | CODEMASTERS), // Dinobasher - Starring Bignose the Caveman [GG] [Proto]
    (0x23283f37, USA | SMS | SEGA | PHASER), // Operation Wolf [A]
    (0x23bac434, USA | GG | SEGA_X), // Shining Force Gaiden - Final Conflict (JP) [T-Eng]
    (0x276aa542, USA | SMS | NO_MAPPER | GRAPHIC_BOARD), // Sega Graphic Board v2.0 Software (Prototype)
    (0x281d2888, JAPAN | SG2 | RAM_8K_LOW), // Knightmare [Jumbo] (TW)
    (0x29822980, EUROPE | SMS2 | CODEMASTERS), // Cosmic Spacehead
    (0x29bc7fad, JAPAN | SMS | SEGA | FM | PADDLE), // Megumi Rescue
    (0x29e047cc, JAPAN | SG2 | RAM_8K_LOW), // Road Fighter (TW)
    (0x2bcdb8fa, JAPAN | SMS | SEGA | FM), // Doki Doki Penguin Land - Uchuu-Daibouken
    (0x2d48c1d3, EUROPE | SMS2 | SEGA), // Back to the Future Part III
    (0x2da8e943, USA | GG | EEPROM), // Pro Yakyuu GG League
    (0x2e366ccf, JAPAN | SG2_RAM | NO_MAPPER), // The Castle [MSX] (TW)
    (0x2e7166d5, JAPAN | SG2 | RAM_8K_LOW), // The Legend of Kage (TW)
    (0x2f2e3bc9, USA | SMS | SEGA | FM), // Zillion II - The Tri Formation
    (0x301a59aa, USA | SMS | SEGA | FM), // Miracle Warriors - Seal of The Dark Lord [Proto]
    (0x306d5f78, JAPAN | SG2 | RAM_8K_LOW), // Rally-X [DahJee] (TW)
    (0x3084cf11, USA | SMS | SEGA | FM), // Bomber Raid
    (0x311d2863, USA | GG_SMS | SEGA), // Prince of Persia [A][SMS-GG]
    (0x315917d4, JAPAN | SMS | SEGA | PADDLE), // Woody Pop
    (0x31b8040b, USA | SMS | SEGA | FM | GLASSES), // Maze Hunter 3-D
    (0x32759751, JAPAN | SMS | SEGA | FM), // Y's (J)
    (0x332a847d, EUROPE | SMS2 | SEGA), // NBA Jam [Proto]
    (0x3382d73f, JAPAN | GG_SMS | SEGA), // Olympic Gold (TW) [SMS-GG]
    (0x354bee78, JAPAN | GG_SMS | SEGA), // Paperboy [v1] (TW) [SMS-GG]
    (0x36ebcd6d, USA | GG | EEPROM), // Majors Pro Baseball
    (0x380d7400, JAPAN | SMS | MULTI_4X8K), // Game Mo-eumjip 188 Hap [v0] (KR)
    (0x38b3a72f, JAPAN | SMS | MULTI_8K), // Game Chongjiphap 200 (KR).sms
    (0x3ace6335, USA | GG | CODEMASTERS), // CJ Elephant Fugitive [Proto]
    (0x3c339d9e, JAPAN | SMS | ZEMINA_4X8K), // Zemina Best 88 (KR)
    (0x3cff6e80, USA | SMS | SEGA | FM), // Casino Games
    (0x3d8d0dd6, USA | GG | EEPROM), // World Series Baseball [v0]
    (0x40414556, JAPAN | SG2 | RAM_8K_LOW), // The Goonies [DahJee] (TW)
    (0x4077efd9, USA | SMS | SEGA | FM), // Power Strike
    (0x4088eeb4, JAPAN | SMS | HICOM), // Hi-Com 3-in-1 The Best Game Collection (Vol. 6) (KR)
    (0x41c948bf, JAPAN | SMS | SEGA | SPORTS_PAD), // Sports Pad Soccer
    (0x42fc47ee, USA | SMS | SEGA | FM), // Rampage
    (0x4342db9d, JAPAN | SMS | MULTI_32K), // 11 Hap Gam-Boy (KR)
    (0x43def05d, USA | SMS | SEGA | GLASSES | PHASER), // Missile Defense 3D [Proto]
    (0x44136a72, JAPAN | GG_SMS | SEGA), // Forgotten Worlds (TW) [SMS-GG]
    (0x445525e2, JAPAN | SMS | MSX_8K), // Penguin Adventure (KR)
    (0x45c50294, EUROPE | SMS2 | SEGA), // Jogos de Verao II (BR)
    (0x45f058d6, USA | GG_SMS | SEGA), // Prince of Persia [B][SMS-GG]
    (0x4752cae7, USA | SMS | SEGA | FM), // SpellCaster
    (0x4762e022, JAPAN | GG_SMS | SEGA), // Kung Fu Kid (TW) [SMS-GG]
    (0x47fa618d, USA | MD | SEGA | FM), // Charles MacDonald's Mode 5 Demo Program
    (0x4847bc91, JAPAN | SMS | SEGA | FM), // Masters Golf [Proto]
    (0x48651325, USA | SMS | SEGA | FM), // Golfamania
    (0x48d44a13, JAPAN | SMS | NO_MAPPER | FM), // BIOS (J)
    (0x4b051022, USA | SMS | SEGA | PHASER), // Shooting Gallery
    (0x4cc11df9, JAPAN | SMS | SEGA | FM), // Alien Syndrome (J)
    (0x4e202aa2, JAPAN | SMS | MULTI_2X16K_V2), // Super Game 180 (KR)
    (0x4e684ec0, USA | SMS | SEGA | FM | GLASSES), // Out Run 3-D [Proto]
    (0x516ed32e, USA | SMS | SEGA | FM), // Kenseiden
    (0x51bd14be, USA | SMS | SEGA | FM), // Time Soldiers
    (0x5359762d, USA | SMS | SEGA | PHASER), // Wanted
    (0x53904167, JAPAN | MD | MULTI_16K_32K_V1), // Jaemiissneun Game Mo-eumjip 65 Hap [SMS-MD] (KR)
    (0x5589d8d2, USA | SMS | SEGA | FM), // Out Run
    (0x55f929ce, JAPAN | GG_SMS | SEGA), // Choplifter (TW) [SMS-GG]
    (0x56201996, USA | GG_SMS | SEGA), // R.C. Grand Prix [SMS-GG]
    (0x56bd2455, JAPAN | SMS | SEGA | FM), // Doki Doki Penguin Land - Uchuu-Daibouken [Proto]
    (0x56dcb2d4, USA | SMS | SEGA | GLASSES | PHASER), // 3D Gunner [Proto]
    (0x578a8a38, USA | GG | EEPROM), // World Series Baseball '95
    (0x58d5fc48, USA | SMS | SEGA | FM | GLASSES), // Blade Eagle 3-D [Proto]
    (0x59840fd6, USA | GG_SMS | SEGA), // Castle of Illusion - Starring Mickey Mouse [SMS-GG]
    (0x5b3b922c, EUROPE | SMS2 | SEGA), // Sonic the Hedgehog 2 [V0]
    (0x5b5f9106, JAPAN | SMS | SEGA | FM), // Nekyuu Kousien
    (0x5cbd1163, JAPAN | SG2 | RAM_8K_LOW), // Tank Battalion (TW)
    (0x5cbfe997, USA | SMS | SEGA | FM), // Alien Syndrome
    (0x5dabfdc3, USA | SMS | SEGA | FM), // Golfamania [Proto]
    (0x5e4b454e, JAPAN | GG_SMS | SEGA), // Argos no Juujiken (TW) [SMS-GG]
    (0x5e53c7f7, USA | GG | CODEMASTERS), // Ernie Els Golf
    (0x5e7b18c8, JAPAN | GG_SMS | MSX_16K), // Wonder Kid [Proto]
    (0x5fc74d2a, USA | SMS | SEGA | PHASER), // Gangster Town
    (0x63a7f906, JAPAN | GG_SMS | SEGA), // Strider (TW) [SMS-GG]
    (0x643b6b76, JAPAN | MARK3 | NO_MAPPER), // Block Hole (KR)
    (0x6586bd1f, JAPAN | SMS | SEGA | FM), // Masters Golf
    (0x6605d36a, JAPAN | SMS | SEGA | FM), // Phantasy Star (J)
    (0x660bf6ec, JAPAN | SMS | MULTI_8K), // Super Multi Game - Super 75 in 1 (KR)
    (0x6630e5fd, JAPAN | GG_SMS | SEGA), // Aerial Assault (TW) [SMS-GG]
    (0x679e1676, USA | SMS | SEGA | FM), // Wonder Boy III: The Dragon's Trap
    (0x69fc1494, JAPAN | SG2_RAM | NO_MAPPER), // Bomberman Special (TW)
    (0x6bd5c2bf, USA | SMS | SEGA | FM | GLASSES), // Space Harrier 3-D
    (0x6c827520, USA | SMS | SEGA | FM), // Galaxy Force (U)
    (0x6caa625b, USA | GG | CODEMASTERS), // Cosmic Spacehead [GG]
    (0x6d309ac5, JAPAN | SMS | SEGA), // Power Boggle Boggle (KR)
    (0x6ebfe1c3, JAPAN | SMS | HICOM), // Hi-Com 3-in-1 The Best Game Collection (Vol. 2) (KR)
    (0x6f8e46cf, JAPAN | GG_SMS | SEGA), // Alex Kidd in Miracle World (TW) [SMS-GG]
    (0x6fe448a5, JAPAN | GG_SMS | SEGA), // Great Basketball (TW) [SMS-GG]
    (0x70e89681, JAPAN | SMS | SEGA | FM), // Phantasy Star (J) [T-Eng v1.02]
    (0x71deba5a, JAPAN | GG | SEGA), // Pop Breaker
    (0x72420f38, EUROPE | SMS2 | SEGA), // Addams Familly
    (0x72981057, USA | GG | CODEMASTERS), // CJ Elephant Fugitive
    (0x76c5bdfb, JAPAN | GG_SMS | KOREA_16K_V2), // Jang Pung II [SMS-GG] (KR)
    (0x77db4704, JAPAN | SG2 | NO_MAPPER), // Q*Bert
    (0x77efe84a, JAPAN | SMS | MSX_8K), // Cyborg Z (KR)
    (0x79ac8e7f, USA | SMS | SEGA | FM | PHASER), // Rescue Mission
    (0x7abc70e9, JAPAN | SMS | SEGA | FM), // Family Games (Party Games)
    (0x7bb81e3d, JAPAN | GG_SMS | SEGA), // Taito Chase H.Q (J) [SMS-GG]
    (0x7c55057c, JAPAN | SG2 | RAM_8K_LOW), // Zanac [DahJee] (TW)
    (0x7cd51467, JAPAN | SMS | ZEMINA_16K_32K), // Zemina 4-in-1 (Q-Bert, Sports 3, Gulkave, Pooyan) (KR)
    (0x7d59283b, JAPAN | GG_SMS | SEGA), // Scramble Spirits (TW) [SMS-GG]
    (0x7e0ef8cb, JAPAN | SMS | SEGA | FM), // Super Racing
    (0x7eaed675, JAPAN | GG_SMS | SEGA), // Lord of Sword (TW) [SMS-GG]
    (0x7f667485, JAPAN | MD | MULTI_16K_32K_V1), // Mega Mode Super Game 138 [SMS-MD] (KR)
    (0x7f7f009d, JAPAN | SG2 | NO_MAPPER), // Circus Charlie (KR)
    (0x8132ab2c, JAPAN | SMS | SEGA | FM), // Tensai Bakabon
    (0x81a36a4f, JAPAN | SMS | HICOM), // Hi-Com 3-in-1 The Best Game Collection (Vol. 3) (KR)
    (0x82c09b57, JAPAN | SMS | HICOM), // Hi-Com 3-in-1 The Best Game Collection (Vol. 5) (KR)
    (0x8333c86e, JAPAN | SMS | HICOM), // Hi-Com 8-in-1 The Best Game Collection (Vol. 2) (KR)
    (0x83f0eede, JAPAN | SMS | MSX_8K), // Street Master (KR)
    (0x85cfc9c9, EUROPE | SMS2 | SEGA), // Taito Chase H.Q.
    (0x861b6e79, USA | SMS | SEGA | PHASER), // Assault City [Light Phaser]
    (0x871562b0, JAPAN | SMS | SEGA | FM | GLASSES), // Maze Walker
    (0x8813514b, EUROPE | SMS2 | CODEMASTERS), // Excellent Dizzy Collection, The [Proto]
    (0x89b79e77, JAPAN | SMS | KOREA_16K_V1), // Dodgeball King (KR)
    (0x89efcc22, JAPAN | GG_SMS | SEGA), // Secret Command (TW) [SMS-GG]
    (0x8cbef0c1, USA | SMS | SEGA | FM), // Wonder Boy in Monster Land
    (0x8d2d695d, JAPAN | SMS | HICOM), // Hi-Com 3-in-1 The Best Game Collection (Vol. 4) (KR)
    (0x8ecd201c, USA | SMS | SEGA | FM | GLASSES), // Blade Eagle 3-D
    (0x908e7524, USA | SMS | SEGA | FM), // Cyborg Hunter
    (0x9195c34c, JAPAN | SMS | MSX_8K), // Super Boy 3 (KR)
    (0x919b4b6e, JAPAN | MD | MULTI_16K_32K_V2), // Mega Mode Super Game 30 [SMS-MD] (KR)
    (0x91a0fc4e, USA | SMS | SEGA | FM), // Global Defense [Proto]
    (0x91e93385, USA | SMS | SEGA | PHASER), // Hang-On / Safari Hunt [BIOS]
    (0x929222c4, JAPAN | SMS | KOREA_16K_V1), // Jang Pung II (KR)
    (0x955a009e, JAPAN | SMS | SEGA | FM), // Hoshi wo Sagashite
    (0x96b3f29e, EUROPE | SMS2 | SEGA), // Sonic Blast (BR)
    (0x96e16fe4, JAPAN | GG_SMS | SEGA), // E-SWAT [v1] (TW) [SMS-GG]
    (0x97d03541, JAPAN | SMS | KOREA_16K_V1), // Sangokushi 3 (KR)
    (0x98af0236, JAPAN | SMS | HICOM), // Hi-Com 3-in-1 The Best Game Collection (Vol. 1) (KR)
    (0x98cf1254, JAPAN | GG_SMS | SEGA), // Thunder Blade (TW) [SMS-GG]
    (0x98e4ae4a, USA | SMS | SEGA | FM), // Great Golf
    (0x98f64975, JAPAN | GG_SMS | SEGA), // Black Belt (TW) [SMS-GG]
    (0x9942b69b, JAPAN | GG_SMS | SEGA), // Castle of Illusion - Starring Mickey Mouse (J) [SMS-GG]
    (0x9a8b28ec, USA | SMS | SEGA | FM), // Scramble Spirits
    (0x9afab511, JAPAN | SMS | SEGA | FM), // Game De Check! Koutsuu Anzen [Proto] (JP)
    (0x9c76fb3a, JAPAN | GG_SMS | SEGA), // Rastan Saga (J) [SMS-GG]
    (0x9e9deb18, JAPAN | SMS | SEGA | FM), // Game De Check! Koutsuu Anzen [Proto] (JP) [T-Eng]
    (0x9f951756, EUROPE | SMS2 | SEGA), // RoboCop 3
    (0x9fa727a0, USA | GG_SMS | KOREA_16K_V2), // Street Hero [Proto 0] [SMS-GG] (US)
    (0xa04cf71a, JAPAN | SMS | SEGA | FM), // Phantasy Star (J) [T-Eng v2.00]
    (0xa05258f5, JAPAN | SMS | MSX_8K), // Wonsiin (KR)
    (0xa109a6fe, EUROPE | SMS2 | SEGA), // Power Strike II
    (0xa2f9c7af, USA | GG_SMS | SEGA), // Olympic Gold [B][SMS-GG]
    (0xa3ef13cb, USA | SMS | SEGA | FM | GLASSES), // Zaxxon 3-D
    (0xa4852757, USA | SMS | SEGA | FM), // Captain Silver
    (0xa4ac35d8, USA | SMS | SEGA | FM), // Galaxy Force
    (0xa51376fe, USA | SMS | SEGA | FM), // Golvellius - Valley of Doom
    (0xa55d89f3, USA | SMS | SEGA | FM), // Double Dragon
    (0xa577ce46, EUROPE | SMS2 | CODEMASTERS), // Micro Machines
    (0xa67f2a5c, JAPAN | SMS | MULTI_16K), // 4-Pak All Action (KR)
    (0xa6fa42d0, JAPAN | SMS | SEGA | FM | PADDLE), // Galactic Protector
    (0xa841c0b7, JAPAN | SMS | MULTI_2X16K_V2), // Super Game 52 Hap (KR)
    (0xa908cff5, USA | SMS | SEGA | PHASER), // Spacegun
    (0xaa140c9c, USA | GG_SMS | CODEMASTERS), // Excellent Dizzy Collection, The [SMS-GG]
    (0xaa7d6f45, JAPAN | SMS | SEGA | FM), // Lord of Sword
    (0xaaac12cf, JAPAN | SG2_RAM | NO_MAPPER), // Rally-X (TW)
    (0xaab67ec3, USA | SMS | SEGA | FM), // Shanghai
    (0xab07ecd4, JAPAN | SMS | MULTI_8K), // Super Game World 260 Hap (KR)
    (0xab67c6bd, JAPAN | GG_SMS | SEGA), // Shadow Dancer - The Secret Of Shinobi (TW) [SMS-GG]
    (0xabd48ad2, USA | SMS | SEGA | FM | GLASSES), // Poseidon Wars 3-D
    (0xac2ea669, JAPAN | GG_SMS | SEGA), // Shadow of the Beast (TW) [SMS-GG]
    (0xac6009a7, USA | SMS | SEGA | FM), // California Games
    (0xad9ff469, JAPAN | GG_SMS | SEGA), // Cyber Shinobi, The (TW) [SMS-GG]
    (0xae920e4b, USA | SMS | SEGA | FM), // Thunder Blade
    (0xaf4f14bc, JAPAN | SG | RAM_2K), // Othello (J)
    (0xb1da6a30, JAPAN | SMS | SEGA | FM), // Super Wonder Boy Monster World
    (0xb52d60c8, USA | SMS | SEGA | FM), // Ultima IV
    (0xb6207f0d, JAPAN | GG_SMS | SEGA), // Hokuto no Ken (TW) [SMS-GG]
    (0xb746a6f5, USA | SMS | SEGA | FM), // Global Defense
    (0xb81f6fa5, USA | SMS | SEGA | FM), // Captain Silver (U)
    (0xb8b141f9, USA | SMS | SEGA | FM), // Fantasy Zone II
    (0xb948752e, JAPAN | GG_SMS | SEGA), // Final Bubble Bobble (TW) [SMS-GG]
    (0xb9664ae1, EUROPE | SMS2 | CODEMASTERS), // Fantastic Dizzy
    (0xb9fdf6d9, JAPAN | SMS | SEGA | FM), // Haja no Fuuin
    (0xba5d2776, JAPAN | SMS | MULTI_2X16K_V2), // Super Game 200 (KR)
    (0xba5ec0e3, JAPAN | SMS | MULTI_4X8K), // 128 Hap (KR)
    (0xbb38cfd7, USA | GG | EEPROM), // World Series Baseball [v1]
    (0xbb54b6b0, USA | SMS | SEGA | FM), // R-Type
    (0xbba2fe98, USA | SMS | SEGA | FM), // Altered Beast
    (0xbba74147, USA | SMS | SEGA | FM | GLASSES), // Zaxxon 3-D [Proto]
    (0xbd1cc7df, JAPAN | SMS | SEGA), // Super Tetris (KR)
    (0xbea27d5c, JAPAN | SMS | SEGA | FM), // Opa Opa
    (0xbf0411ad, JAPAN | SMS | SEGA | FM), // Maou Golvellius
    (0xc0ac6956, JAPAN | SMS | MULTI_16K_32K_V1), // Pigu-Wang 7 Hap - Jaemiiss-neun Game Mo-eumjip (KR)
    (0xc0ce19b1, JAPAN | SMS | SEGA | FM), // Thunder Blade (J)
    (0xc0e25d62, EUROPE | SMS2 | SEGA), // California Games II
    (0xc13896d5, USA | SMS | SEGA | FM), // Alex Kidd: The Lost Stars
    (0xc1756bee, USA | GG | CODEMASTERS), // Pete Sampras Tennis
    (0xc21e6cd0, USA | GG | CODEMASTERS), // Micro Machines [GG] [Proto]
    (0xc29bb8cd, JAPAN | SMS | MULTI_8K), // Super Game World 75 Hap (KR)
    (0xc547eb1b, USA | SMS | SEGA | FM), // Rastan
    (0xc550b4f0, JAPAN | SG2 | RAM_8K_LOW), // TwinBee (TW)
    (0xc597ba5d, USA | GG | CODEMASTERS), // Pete Sampras Tennis (US)
    (0xc5a67b95, JAPAN | SG2 | NO_MAPPER), // Othello Multivision BIOS
    (0xc722fb42, JAPAN | SMS | SEGA | FM), // Fantasy Zone II (J)
    (0xc76601e0, JAPAN | SMS | MULTI_4X8K), // Game Mo-eumjip 188 Hap [v1] (KR)
    (0xc8381def, USA | GG_SMS | SEGA), // Taito Chase H.Q [SMS-GG]
    (0xc888222b, USA | GG_SMS | CODEMASTERS), // Fantastic Dizzy [SMS-GG]
    (0xc9dbf936, EUROPE | SMS2 | SEGA), // Home Alone
    (0xc9dd4e5f, JAPAN | SMS | SEGA), // Woody Pop (Super Arkanoid)
    (0xca1d3752, EUROPE | SMS2 | SEGA), // Space Harrier [50 Hz]
    (0xcacdf759, JAPAN | GG_SMS | SEGA), // Quartet (TW) [SMS-GG]
    (0xcafd2d83, JAPAN | GG_SMS | SEGA), // Prince of Persia (TW) [SMS-GG]
    (0xcc521975, USA | GG_SMS | SEGA), // Cave Dude [Proto] [SMS-GG]
    (0xce5648c3, JAPAN | SG2 | RAM_8K_LOW), // Bomberman Special [DahJee] (TW)
    (0xd0263024, JAPAN | GG_SMS | SEGA), // Seishun Scandal (TW) [SMS-GG]
    (0xd11d32e4, JAPAN | SMS | SEGA | FM), // Kujakuou
    (0xd282ef71, JAPAN | GG_SMS | SEGA), // Submarine Attack (TW) [SMS-GG]
    (0xd29889ad, USA | SMS | SEGA | FM), // Fantasy Zone: The Maze
    (0xd2edd329, JAPAN | SG2_RAM | NO_MAPPER), // Road Fighter (TW)
    (0xd3056492, JAPAN | SMS | MULTI_8K), // Super Game 270 Hap ~ Jaemissneun-270 (KR)
    (0xd6f2bfca, EUROPE | SMS2 | SEGA), // Sonic the Hedgehog 2 [V1]
    (0xd6f43dda, USA | SMS | SEGA | FM | GLASSES), // Out Run 3-D
    (0xd8169fe2, JAPAN | SMS | ZEMINA_4X8K), // Zemina Best 39 (KR)
    (0xd8c4165b, JAPAN | SMS | SEGA | FM), // Aleste
    (0xd9a7f170, USA | GG | CODEMASTERS), // Man Overboard!
    (0xd9ef7d69, JAPAN | SMS | MULTI_32K_16K), // Super Game 270 (KR)
    (0xda5a7013, USA | SMS | SEGA | PHASER), // Rambo 3
    (0xda8e95a9, USA | GG_SMS | SEGA), // WWF Wrestlemania Steel Cage Challenge [SMS-GG]
    (0xdbe8895c, USA | GG | CODEMASTERS), // Micro Machines 2 - Turbo Tournament
    (0xdd4a661b, JAPAN | SG | TEREBI), // Terebi Oekaki
    (0xde9f8517, USA | SMS | SEGA | FM), // Ultima IV [Proto]
    (0xdf7cbfa5, JAPAN | SG2 | RAM_8K_LOW), // Pippols (TW)
    (0xdfb0b161, USA | SMS | SEGA | FM), // Vigilante
    (0xe030e66c, USA | SMS | SEGA | FM), // Parlour Games
    (0xe0816bb7, JAPAN | SG2 | RAM_8K_LOW), // Star Soldier [DahJee] (TW)
    (0xe167a561, USA | SMS | SEGA | PHASER), // Hang-On / Safari Hunt
    (0xe1fff1bb, JAPAN | SMS | SEGA | FM), // Shinobi (J)
    (0xe316c06d, JAPAN | SMS | MSX_8K_NEMESIS), // Nemesis (KR)
    (0xe421e466, JAPAN | SMS | SEGA | FM), // Chouon Senshi Borgman
    (0xe42e4998, USA | SMS | SEGA | SPORTS_PAD), // Sports Pad Football
    (0xe532716f, JAPAN | GG_SMS | SEGA), // R-Type (TW) [SMS-GG]
    (0xe5f789b9, USA | GG_SMS | SEGA), // Predator 2 [SMS-GG]
    (0xe6ad4d4b, JAPAN | SMS | MULTI_8K), // Super Game World 30 Hap [v1] (KR)
    (0xe6c9c046, JAPAN | SMS | ZEMINA_4X8K), // Zemina Best 25 (KR)
    (0xe79bb689, USA | SMS | SEGA | GLASSES | PHASER), // Missile Defense 3D [BIOS]
    (0xe7f62e6d, USA | SMS | SEGA | FM), // Cloud Master
    (0xe8215c2e, USA | SMS | SEGA | PHASER), // Marksman Shooting / Trap Shooting / Safari Hunt
    (0xe8511b08, USA | SMS | SEGA | FM), // Lord of The Sword
    (0xe8b82066, JAPAN | SMS | SEGA | FM), // Y's (J) [Demo]
    (0xe8ea842c, USA | SMS | SEGA | PHASER), // Marksman Shooting / Trap Shooting
    (0xea5c3a6f, USA | SMS2 | CODEMASTERS), // Dinobasher - Starring Bignose the Caveman [Proto]
    (0xeb7790de, JAPAN | SMS | MULTI_8K), // Super Multi Game - Super 125 in 1 (KR)
    (0xedb13847, JAPAN | SMS | MULTI_2X16K_V1), // Super Game 45 (KR)
    (0xf037ec00, USA | GG_SMS | SEGA), // Out Run Europa (US) [SMS-GG]
    (0xf42e145c, EUROPE | SMS2 | SEGA), // Quest for the Shaven Yak Starring Ren Hoek & Stimpy (BR)
    (0xf4f848c2, JAPAN | GG_SMS | SEGA), // Double Dragon (TW) [SMS-GG]
    (0xf60e71ec, JAPAN | MD | MULTI_16K_32K_V1), // Jaemiissneun Game Mo-eumjip 42 Hap [SMS-MD] (KR)
    (0xf7c524f6, USA | GG | CODEMASTERS), // Micro Machines [GG]
    (0xf8176918, EUROPE | SMS2 | SEGA), // Sensible Soccer
    (0xf89af3cc, JAPAN | SMS | MSX_8K), // Knightmare II: The Maze of Galious (KR)
    (0xf97e9875, USA | SMS | SEGA | FM), // Penguin Land
    (0xf9dbb533, JAPAN | SMS | SEGA | FM | PADDLE), // Alex Kidd BMX Trial
    (0xfab6f52f, USA | SMS2 | NO_MAPPER | MASTER_TAP), // BOom (v1.0)
    (0xfb163003, JAPAN | GG_SMS | SEGA), // Doki Doki Penguin Land - Uchuu-Daibouken (TW) [SMS-GG]
    (0xfb481971, USA | GG_SMS | KOREA_16K_V2), // Street Hero [Proto 1] [SMS-GG] (US)
    (0xfba94148, JAPAN | SMS | HICOM), // Hi-Com 8-in-1 The Best Game Collection (Vol. 1) (KR)
    (0xfbe5cfbb, USA | SMS | SEGA | GLASSES | PHASER), // Missile Defense 3D
    (0xfbf96c81, USA | SMS | SEGA | FM | GLASSES), // Blade Eagle 3-D (BR)
    (0xfc87463c, JAPAN | SG2 | RAM_8K_LOW), // Yie Ar Kung-Fu II (TW)
    (0xff614eb3, USA | SMS | SEGA | FM), // Aztec Adventure
    (0xff67359b, USA | SMS2 | SEGA), // DataStorm (homebrew)
    (0xffc4ee3f, JAPAN | SG2_RAM | NO_MAPPER), // Magical Kid Wiz (TW)
];

/// Cartridges GPGX's database lacks, which it runs wrongly, sorted by CRC:
/// Game Gear games converted to the Master System, whose palettes and Pause
/// handler work only in Master System mode, and a translation that sets the
/// Sega mapper's bank shift bits as if they did nothing.
#[rustfmt::skip]
const MORE_CARTS: &[(u32, u16)] = if cfg!(feature = "gpgx-parity") { &[] } else { &[
    (0x23465dfb, USA | GG | SEGA_X), // Shining Force Gaiden - Final Conflict (JP) [T+Eng 29Nov2005]
    (0x444abb05, USA | GG_SMS | SEGA), // Frogger [Proto] [GG2SMS v0.92]
    (0x979263d8, USA | GG_SMS | SEGA), // Power Strike II [GG2SMS v1.0]
    (0xb37c3ea8, USA | GG_SMS | SEGA), // Pop Breaker (JP) [GG2SMS v1.0]
    (0xb672ae7a, USA | GG_SMS | SEGA), // Berlin no Kabe (JP) [GG2SMS v1.0]
    (0xbdfb09f6, USA | GG_SMS | SEGA), // Pop Breaker (JP) [GG2SMS v1.1]
    (0xdc477a0d, USA | GG_SMS | SEGA), // Berlin no Kabe (JP) [GG2SMS v1.1]
    (0xf5d98348, USA | GG_SMS | SEGA), // Frogger [Proto] [GG2SMS v0.91]
    (0xfb7c7bf8, USA | GG_SMS | SEGA), // Pac-Man (JP) [GG2SMS v0.91]
] };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_sorted_and_share_no_cartridge() {
        let sorted = |t: &[(u32, u16)]| t.windows(2).all(|p| p[0].0 < p[1].0);
        assert!(sorted(CARTS) && sorted(MORE_CARTS));
        for (crc, _) in MORE_CARTS {
            assert!(CARTS.binary_search_by_key(crc, |c| c.0).is_err());
        }
    }

    #[test]
    fn cartridges_gpgx_does_not_know() {
        let found = |crc| find(crc).map(|c| (c.console, c.board));
        let (hack, translation) = (found(0xb37c_3ea8), found(0x2346_5dfb));
        if cfg!(feature = "gpgx-parity") {
            assert_eq!((hack, translation), (None, None));
            return;
        }
        assert_eq!(hack, Some((Console::GameGearSms, Board::Sega)));
        let no_shift = Board::Mapper(Mapper::SegaX);
        assert_eq!(translation, Some((Console::GameGear, no_shift)));
        assert!(find(0x2346_5dfb).unwrap().high_ix);
        assert!(!find(0xb37c_3ea8).unwrap().high_ix);
    }
}
