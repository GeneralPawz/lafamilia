//! Where in a shop a thing is found.
//!
//! The sections follow the way through a typical shop, so a list sorted by
//! them is a walk with no turning back. [`guess_section`] places a typed
//! name from a table of German and English words; a name it does not know
//! lands in `other`, and a person's own choice always beats the guess.
//!
//! The table is matched in this order of trust: a whole word (`Milch`),
//! a word with an ending of the plural or the case (`Tomaten`), a word that
//! starts the name closely (`Bananas`), and the last part of a compound
//! (`Bio-Vollmilch` is `Milch`, `Apfelsaft` is `Saft`): in German the last
//! part says what a thing is. The longest match wins, and a match on the
//! last word of the name counts for a little more, since in English the
//! thing comes last (`orange juice`).

use std::sync::OnceLock;

/// The sections in the order of a typical shop.
pub const SECTIONS: [&str; 15] = [
    "produce",
    "bakery",
    "meat",
    "dairy",
    "frozen",
    "pantry",
    "baking",
    "breakfast",
    "snacks",
    "drinks",
    "household",
    "hygiene",
    "baby",
    "pet",
    "other",
];

/// What a name falls under when nothing in the table fits.
pub const OTHER: &str = "other";

/// A match on the name's last word counts this much longer.
const LAST_WORD_BONUS: usize = 3;

/// Short words that may end a compound, such as `Vanilleeis`. Other words
/// of fewer than four letters match whole words only: `Ei` is not in `Brei`.
const SHORT_ENDINGS: [&str; 3] = ["eis", "tee", "oel"];

/// Endings of plural and case that are taken off to find a word again.
const INFLECTIONS: [&str; 6] = ["en", "n", "e", "s", "er", "es"];

/// Words of the table by section. Several words in one name are joined by
/// `_`. A word has one section only; a compound that means something else
/// than its last part is a word of its own (`Schwein` is no `Wein`).
const WORDS: &[(&str, &str)] = &[
    (
        "produce",
        "apfel äpfel birne birnen banane bananen banana bananas orange orangen mandarine \
         mandarinen clementine clementinen zitrone zitronen limette limetten traube trauben \
         weintrauben erdbeere erdbeeren himbeere himbeeren heidelbeere heidelbeeren \
         blaubeeren brombeere brombeeren johannisbeeren kirsche kirschen pflaume pflaumen \
         zwetschgen pfirsich nektarine aprikose melone wassermelone ananas mango avocado kiwi \
         grapefruit kokosnuss obst gemüse tomate tomaten gurke gurken salatgurke paprika \
         zucchini aubergine möhre möhren karotte karotten kartoffel kartoffeln süßkartoffel \
         zwiebel zwiebeln knoblauch lauch porree sellerie fenchel brokkoli blumenkohl kohl \
         kohlrabi spinat salat rucola radieschen rettich champignons pilz pilze spargel \
         ingwer petersilie schnittlauch basilikum dill koriander minze thymian rosmarin \
         kräuter kürbis maiskolben rote_bete chicorée mangold \
         apple apples pear pears lemon lemons lime limes grapes grape strawberry strawberries \
         raspberries raspberry blueberries blueberry cherries peach plum plums fruit \
         vegetables veg tomatoes tomato cucumber cucumbers carrot carrots potato potatoes \
         onion onions garlic leek celery cauliflower cabbage lettuce arugula radish \
         mushroom mushrooms asparagus parsley chives herbs pumpkin bell_pepper peppers",
    ),
    (
        "bakery",
        "brot brötchen semmel semmeln baguette ciabatta toast toastbrot vollkornbrot \
         weißbrot brezel brezeln croissant croissants kuchen torte gebäck laugenbrezel \
         laugenstange berliner krapfen donut donuts muffin muffins teilchen hefezopf zopf \
         fladenbrot pita naan knäckebrot \
         bread rolls bun buns bagel bagels cake pastry pastries loaf",
    ),
    (
        "meat",
        "fleisch hack hackfleisch hähnchen hühnchen huhn hähnchenbrust pute putenbrust \
         rind rindfleisch rinderhack schwein schweinefleisch schnitzel steak braten kotelett \
         bratwurst wurst würstchen salami schinken kochschinken speck bacon leberkäse lachs \
         forelle fisch garnelen gyros mettwurst aufschnitt lamm gans filet nacken \
         chicken beef pork ham sausage sausages mince turkey salmon fish lamb meat \
         cold_cuts bratwürste",
    ),
    (
        "dairy",
        "milch vollmilch joghurt jogurt yoghurt quark skyr käse frischkäse gouda edamer \
         emmentaler parmesan mozzarella feta camembert brie schmelzkäse butter margarine \
         sahne schlagsahne schmand saure_sahne fraiche ei eier eigelb kefir pudding \
         mascarpone ricotta hüttenkäse haferdrink sojadrink mandeldrink tofu teig hummus \
         milk yogurt cheese cream eggs egg cheddar sour_cream",
    ),
    (
        "frozen",
        "tiefkühlgemüse tiefkühlspinat rahmspinat tiefkühlerbsen tk pizza pommes \
         pommes_frites eis eiscreme speiseeis fischstäbchen kroketten rösti nuggets \
         eiswürfel frozen ice_cream icecream fish_fingers",
    ),
    (
        "pantry",
        "nudel nudeln spaghetti pasta penne fusilli reis basmatireis risotto couscous bulgur \
         quinoa linsen bohne bohnen kichererbsen erbsen mais dosen dose konserve konserven \
         öl olivenöl rapsöl sonnenblumenöl sesamöl essig balsamico senf ketchup mayonnaise \
         mayo soße sauce sojasauce tomatenmark passierte_tomaten dosentomaten pesto salz \
         pfeffer gewürz gewürze paprikapulver curry zimt muskat muskatnuss oregano suppe \
         brühe gemüsebrühe fertiggericht thunfisch sardinen oliven dressing essiggurken \
         gewürzgurken sauerkraut erdnussbutter tortilla kokosmilch tahin \
         rice noodles lentils beans chickpeas oil vinegar mustard spices \
         cinnamon soup stock broth canned tinned tuna olives peanut_butter olive_oil \
         tomato_paste tomato_sauce pepper",
    ),
    (
        "baking",
        "mehl weizenmehl zucker puderzucker vanillezucker backpulver natron hefe \
         trockenhefe vanille vanilleextrakt speisestärke stärke backpapier backmischung \
         kuvertüre schokoglasur streusel rosinen mandeln kokosraspel marzipan gelatine \
         puddingpulver tortenguss sahnesteif backaroma zuckerguss backkakao \
         flour sugar baking_powder yeast baking_soda icing_sugar raisins almonds",
    ),
    (
        "breakfast",
        "müsli haferflocken cornflakes cerealien honig marmelade konfitüre nutella \
         nussnougatcreme brotaufstrich aufstrich ahornsirup kaffee kaffeebohnen kaffeebohne \
         kaffeekapseln espresso tee teebeutel kakao frühstück porridge \
         cereal oats honey jam coffee tea cocoa spread",
    ),
    (
        "snacks",
        "chips kartoffelchips tortillachips salzstangen salzgebäck erdnüsse erdnuss nüsse \
         nuss haselnüsse walnüsse cashews pistazien studentenfutter schokolade tafelschokolade \
         riegel schokoriegel keks kekse plätzchen cookies lebkuchen spekulatius stollen \
         dominosteine gummibärchen fruchtgummi bonbons bonbon kaugummi lakritz popcorn \
         cracker crackers waffeln waffel süßigkeiten pralinen marshmallows trockenobst \
         datteln feigen \
         chocolate candy sweets biscuits crisps nuts peanuts",
    ),
    (
        "drinks",
        "wasser mineralwasser sprudel saft schorle apfelschorle cola limonade limo fanta \
         sprite eistee ice_tea bier pils radler wein rotwein weißwein sekt prosecco \
         champagner spirituosen schnaps wodka whisky gin rum likör aperol energy_drink \
         malzbier smoothie getränke tonic kombucha \
         drink juice water soda lemonade beer wine sparkling_water orange_juice apple_juice",
    ),
    (
        "household",
        "spülmittel waschmittel waschpulver weichspüler putzmittel reiniger klarspüler tabs \
         müllbeutel müllsäcke mülltüten küchenrolle küchenpapier toilettenpapier klopapier \
         alufolie frischhaltefolie folie gefrierbeutel beutel batterie batterien glühbirne \
         glühbirnen kerzen teelichter streichhölzer feuerzeug schwamm spülschwamm lappen \
         putztuch tücher staubsaugerbeutel kaffeefilter filtertüten servietten klobürste \
         spülsalz detergent dish_soap washing_powder fabric_softener bin_bags trash_bags \
         paper_towels kitchen_roll toilet_paper toilet_roll aluminium_foil cling_film batteries \
         light_bulb candles sponge",
    ),
    (
        "hygiene",
        "zahnpasta zahnbürste zahncreme shampoo spülung duschgel seife flüssigseife handseife \
         deo deodorant rasierer rasierschaum rasierklingen wattepads wattestäbchen tampons \
         damenbinden slipeinlagen taschentücher kosmetiktücher creme handcreme sonnencreme \
         gesichtscreme bodylotion lotion sonnenmilch reinigungsmilch lippenbalsam haargel \
         haarspray haarfarbe mundspülung zahnseide parfum nagellack pflaster kondome \
         toothpaste toothbrush soap razor cotton_pads tissues",
    ),
    (
        "baby",
        "windel windeln babybrei babynahrung babymilch folgemilch babytee schnuller babyöl \
         wundcreme babyshampoo feuchttücher babygläschen stilleinlagen \
         diapers nappies baby_food baby_wipes formula",
    ),
    (
        "pet",
        "futter katzenfutter hundefutter katzenstreu leckerli leckerlis kauknochen \
         vogelfutter fischfutter tierfutter trockenfutter nassfutter \
         cat_food dog_food cat_litter dog_treats pet_food",
    ),
    (
        "other",
        "blumen blumenstrauß blumenerde geschenk geschenke geschenkpapier briefmarken karte \
         glückwunschkarte zeitung zeitschrift flowers gift stamps newspaper magazine",
    ),
];

/// One word or phrase of the table, folded.
struct Entry {
    words: Vec<String>,
    section: &'static str,
}

fn table() -> &'static [Entry] {
    static TABLE: OnceLock<Vec<Entry>> = OnceLock::new();
    TABLE.get_or_init(|| {
        WORDS
            .iter()
            .flat_map(|(section, words)| {
                words.split_whitespace().map(move |phrase| Entry {
                    words: fold(&phrase.replace('_', " "))
                        .split(' ')
                        .map(str::to_owned)
                        .collect(),
                    section,
                })
            })
            .collect()
    })
}

/// The name as a key: lower case, umlauts and accents written out (`ä` is
/// `ae`, `ß` is `ss`, `é` is `e`), every other mark a space, spaces
/// collapsed. The same product typed two ways has one key.
pub fn normalise(name: &str) -> String {
    fold(name)
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for c in text.chars().flat_map(char::to_lowercase) {
        let written = match c {
            'ä' => "ae",
            'ö' => "oe",
            'ü' => "ue",
            'ß' => "ss",
            'á' | 'à' | 'â' | 'å' => "a",
            'é' | 'è' | 'ê' | 'ë' => "e",
            'í' | 'ì' | 'î' | 'ï' => "i",
            'ó' | 'ò' | 'ô' => "o",
            'ú' | 'ù' | 'û' => "u",
            'ç' => "c",
            'ñ' => "n",
            c if c.is_alphanumeric() => {
                out.push(c);
                space = false;
                continue;
            }
            _ => {
                if !space {
                    out.push(' ');
                    space = true;
                }
                continue;
            }
        };
        out.push_str(written);
        space = false;
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// A word and what is left of it without an ending of plural or case.
fn variants(word: &str) -> Vec<&str> {
    let mut found = vec![word];
    for ending in INFLECTIONS {
        if let Some(stem) = word.strip_suffix(ending)
            && stem.chars().count() >= 3
        {
            found.push(stem);
        }
    }
    found
}

/// How well one word of the name matches a word of the table: the length of
/// what matched, or `None`.
fn word_score(token: &str, word: &str) -> Option<usize> {
    let length = word.chars().count();
    let mut best = None;
    for variant in variants(token) {
        let compound = variant.ends_with(word) && (length >= 4 || SHORT_ENDINGS.contains(&word));
        let hit = (variant == word || compound).then_some(length);
        best = best.max(hit);
    }
    // A word that starts the name with a little more after it.
    if length >= 5 && token.starts_with(word) && token.chars().count() - length <= 2 {
        best = best.max(Some(length - 1));
    }
    best
}

/// The section a name probably belongs to, one of [`SECTIONS`].
pub fn guess_section(name: &str) -> &'static str {
    let folded = fold(name);
    let tokens: Vec<&str> = folded.split(' ').filter(|t| !t.is_empty()).collect();
    let last = tokens.len().saturating_sub(1);
    let mut best: Option<(usize, &'static str)> = None;
    for entry in table() {
        let n = entry.words.len();
        if n > tokens.len() {
            continue;
        }
        for start in 0..=tokens.len() - n {
            let mut score = 0;
            let fits = entry.words.iter().enumerate().all(|(k, word)| {
                let token = tokens[start + k];
                // A phrase is matched word for word, with endings.
                let hit = if n == 1 {
                    word_score(token, word)
                } else {
                    variants(token)
                        .contains(&word.as_str())
                        .then(|| word.chars().count())
                };
                score += hit.unwrap_or(0);
                hit.is_some()
            });
            if !fits {
                continue;
            }
            if start + n - 1 == last {
                score += LAST_WORD_BONUS;
            }
            if best.is_none_or(|(held, _)| score > held) {
                best = Some((score, entry.section));
            }
        }
    }
    best.map_or(OTHER, |(_, section)| section)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn the_table_is_big_and_every_section_exists() {
        let mut words = 0;
        for (section, list) in WORDS {
            assert!(SECTIONS.contains(section), "{section}");
            words += list.split_whitespace().count();
        }
        assert!(words >= 350, "only {words} words");
        // Every section but the fallback has words.
        for section in SECTIONS {
            assert!(WORDS.iter().any(|(s, _)| *s == section), "{section}");
        }
    }

    #[test]
    fn no_word_is_in_two_sections() {
        let mut seen: HashMap<String, &str> = HashMap::new();
        let mut twice = Vec::new();
        for entry in table() {
            let key = entry.words.join(" ");
            if let Some(other) = seen.insert(key.clone(), entry.section) {
                twice.push(format!("{key} ({other}, {})", entry.section));
            }
        }
        assert!(twice.is_empty(), "twice in the table: {twice:?}");
    }

    #[test]
    fn names_are_keys() {
        assert_eq!(normalise("  Bio-Vollmilch 3,5 % "), "bio vollmilch 3 5");
        assert_eq!(normalise("Käse"), normalise("Kaese"));
        assert_eq!(normalise("Müsli"), "muesli");
        assert_eq!(normalise("Crème fraîche"), "creme fraiche");
        assert_eq!(normalise("Weißbrot"), "weissbrot");
        assert_eq!(normalise("MILCH"), normalise("milch"));
        assert_eq!(normalise(""), "");
        assert_eq!(normalise(" - "), "");
    }

    #[test]
    fn names_are_placed_where_a_shop_has_them() {
        let cases = [
            // Whole words.
            ("Milch", "dairy"),
            ("Butter", "dairy"),
            ("Eier", "dairy"),
            ("Brot", "bakery"),
            ("Brötchen", "bakery"),
            ("Äpfel", "produce"),
            ("Bananen", "produce"),
            ("Hähnchenbrust", "meat"),
            ("Nudeln", "pantry"),
            ("Mehl", "baking"),
            ("Kaffee", "breakfast"),
            ("Bier", "drinks"),
            ("Zahnpasta", "hygiene"),
            ("Windeln", "baby"),
            ("Katzenfutter", "pet"),
            ("Alufolie", "household"),
            ("Geschenkpapier", "other"),
            ("Eis", "frozen"),
            ("Pizza", "frozen"),
            ("Schokolade", "snacks"),
            // Endings of plural and case.
            ("Tomaten", "produce"),
            ("Kartoffeln", "produce"),
            ("Gurken", "produce"),
            ("Kekse", "snacks"),
            ("Potatoes", "produce"),
            ("Strawberries", "produce"),
            ("Apples", "produce"),
            ("Bananas", "produce"),
            // Compounds go by their last part.
            ("Bio-Vollmilch", "dairy"),
            ("Apfelsaft", "drinks"),
            ("Orangensaft", "drinks"),
            ("Butterkekse", "snacks"),
            ("Tomatenmark", "pantry"),
            ("Frischkäse", "dairy"),
            ("Kartoffelsalat", "produce"),
            ("Vollkornbrot", "bakery"),
            ("Toastbrot", "bakery"),
            ("Hackfleisch", "meat"),
            ("Putenhack", "meat"),
            ("Rotwein", "drinks"),
            ("Weizenmehl", "baking"),
            ("Meersalz", "pantry"),
            ("Dinkelnudeln", "pantry"),
            ("Milchschokolade", "snacks"),
            ("Müsliriegel", "snacks"),
            ("Reiswaffeln", "snacks"),
            ("Kamillentee", "breakfast"),
            ("Vanilleeis", "frozen"),
            ("Olivenöl", "pantry"),
            ("Allzweckreiniger", "household"),
            ("Weichspüler", "household"),
            ("Schweinefleisch", "meat"),
            ("Tiefkühlpizza", "frozen"),
            ("Eierlikör", "drinks"),
            // The thing comes last in English.
            ("orange juice", "drinks"),
            ("apple juice", "drinks"),
            ("olive oil", "pantry"),
            ("peanut butter", "pantry"),
            ("ice cream", "frozen"),
            ("toilet paper", "household"),
            ("toilet roll", "household"),
            ("Orange Juice 1 l", "drinks"),
            // Words that look like another word.
            ("Schwein", "meat"),
            ("Glühbirne", "household"),
            ("Teebeutel", "breakfast"),
            ("Muskatnuss", "pantry"),
            ("Thunfisch", "pantry"),
            ("Erdnussbutter", "pantry"),
            ("Kokosmilch", "pantry"),
            ("Spülsalz", "household"),
            ("Sonnenmilch", "hygiene"),
            ("Studentenfutter", "snacks"),
            ("Kaffeebohnen", "breakfast"),
            ("Dosentomaten", "pantry"),
            ("passierte Tomaten", "pantry"),
            ("Crème fraîche", "dairy"),
            ("Reis", "pantry"),
            ("Basmatireis", "pantry"),
            ("Lebkuchen", "snacks"),
            ("Salzgebäck", "snacks"),
            ("Klobürste", "household"),
            ("Eiswürfel", "frozen"),
            ("Nussnougatcreme", "breakfast"),
            // Typed with a quantity, a mark or in capitals.
            ("2 l MILCH", "dairy"),
            ("500g Mehl", "baking"),
            ("Bio Eier (6 Stück)", "dairy"),
            ("kaese", "dairy"),
            ("Aepfel", "produce"),
            // Unknown.
            ("Dings", "other"),
            ("", "other"),
            ("xyz", "other"),
        ];
        for (name, section) in cases {
            assert_eq!(guess_section(name), section, "{name}");
        }
        assert!(cases.len() >= 60);
    }

    #[test]
    fn a_guess_is_always_a_section() {
        for name in ["", "Milch", "???", "ß", "a b c", "Schlagsahne-Törtchen"] {
            assert!(SECTIONS.contains(&guess_section(name)), "{name}");
        }
    }
}
