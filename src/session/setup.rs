//! Build decks by card name and configurations from defaults.
use super::*;

impl DeckSpec {
    /// Start a deck with this avatar and three empty piles. Registration checks
    /// the finished list, so this accepts any known card.
    ///
    /// ```
    /// use sorcery_engine::session::*;
    /// # fn main() -> Result<(), UnknownCardName> {
    /// let deck = DeckSpec::new("Seeker")?
    ///     .spellbook(1, "Treasure Map [X=A1]")?
    ///     .spellbook(59, "Grey Wolves")?
    ///     .atlas(4, "Valley")?
    ///     .collection(1, "Wyvern")?;
    /// assert_eq!(deck.spellbook.len(), 60);
    /// assert_eq!(deck.spellbook[0].to_string(), "Treasure Map [X=A1]");
    /// # Ok(()) }
    /// ```
    pub fn new(avatar: &str) -> Result<Self, UnknownCardName> {
        Ok(Self {
            avatar: CardId::from_name(avatar)?,
            atlas: Vec::new(),
            spellbook: Vec::new(),
            collection: Vec::new(),
        })
    }

    /// Add copies to the end of the spellbook. Pile order affects the deal.
    pub fn spellbook(mut self, copies: usize, name: &str) -> Result<Self, UnknownCardName> {
        add(&mut self.spellbook, copies, name)?;
        Ok(self)
    }

    /// Add copies to the end of the atlas. Pile order affects the deal.
    pub fn atlas(mut self, copies: usize, name: &str) -> Result<Self, UnknownCardName> {
        add(&mut self.atlas, copies, name)?;
        Ok(self)
    }

    /// Add copies to the end of the Collection.
    pub fn collection(mut self, copies: usize, name: &str) -> Result<Self, UnknownCardName> {
        add(&mut self.collection, copies, name)?;
        Ok(self)
    }
}

fn add(pile: &mut Vec<CardId>, copies: usize, name: &str) -> Result<(), UnknownCardName> {
    let card = CardId::from_name(name)?;
    pile.extend(std::iter::repeat_n(card, copies));
    Ok(())
}

impl GameConfig {
    /// A Constructed game between two decks, indexed by seat. [Player::P0] goes
    /// first, neither seat has a reference card and the seed is zero.
    /// Set a different [seed](Self::seed) for each match to vary the deal.
    pub fn new(decks: [DeckSpec; 2]) -> Self {
        Self {
            decks,
            references: [None; 2],
            seed: 0,
            first_player: Player::P0.into(),
            format: GameFormat::Constructed,
        }
    }

    /// Set the random stream seed.
    #[must_use]
    pub fn seed(mut self, seed: u32) -> Self {
        self.seed = seed;
        self
    }

    /// Set the starting player.
    #[must_use]
    pub fn first_player(mut self, player: Player) -> Self {
        self.first_player = player.into();
        self
    }

    /// Set the rules format.
    #[must_use]
    pub fn format(mut self, format: GameFormat) -> Self {
        self.format = format;
        self
    }

    /// Set the public reference cards, indexed by seat.
    #[must_use]
    pub fn references(mut self, references: [Option<CardId>; 2]) -> Self {
        self.references = references;
        self
    }
}
