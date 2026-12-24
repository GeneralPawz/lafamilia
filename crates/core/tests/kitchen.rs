//! The kitchen on one phone: recipes, the meal plan, what is missing and
//! cooking, with the platform's HTTP client played by a table of pages.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::Secrets;
use lafamilia_core::{
    Core, CoreConfig, CoreError, HttpHeader, HttpRequest, HttpResponse, IngredientDraft, ItemDraft,
    MealDraft, MealSlot, Need, RecipeDraft, StockState, Take, Transport, TransportError,
};

const SPACE: &str = "home";
const TODAY: &str = "2026-12-21";
const ADA: &str = "https://id.example/ada";

fn space() -> String {
    SPACE.to_owned()
}

fn today() -> String {
    TODAY.to_owned()
}

/// The pages of the web: what an address answers, and what was asked.
#[derive(Default)]
struct Web {
    pages: Mutex<HashMap<String, HttpResponse>>,
    sent: Mutex<Vec<HttpRequest>>,
}

impl Web {
    fn serve(&self, url: &str, status: u16, headers: &[(&str, &str)], body: &[u8]) {
        let headers = headers
            .iter()
            .map(|(name, value)| HttpHeader {
                name: (*name).to_owned(),
                value: (*value).to_owned(),
            })
            .collect();
        self.pages.lock().unwrap().insert(
            url.to_owned(),
            HttpResponse {
                status,
                headers,
                body: body.to_vec(),
            },
        );
    }

    fn page(&self, url: &str, body: &str) {
        self.serve(
            url,
            200,
            &[("Content-Type", "text/html; charset=utf-8")],
            body.as_bytes(),
        );
    }

    fn asked(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.url.clone())
            .collect()
    }
}

#[async_trait::async_trait]
impl Transport for Web {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.sent.lock().unwrap().push(request.clone());
        self.pages
            .lock()
            .unwrap()
            .get(&request.url)
            .cloned()
            .ok_or_else(|| TransportError::Failed {
                reason: format!("no such page {}", request.url),
            })
    }
}

struct Kitchen {
    _dir: tempfile::TempDir,
    core: Arc<Core>,
    web: Arc<Web>,
}

impl Kitchen {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let web = Arc::new(Web::default());
        let config = CoreConfig {
            db_path: dir.path().join("app.db").to_str().unwrap().to_owned(),
            client_id: "lafamilia-android".to_owned(),
            redirect_uri: common::REDIRECT.to_owned(),
            files_dir: dir.path().join("photos").to_str().unwrap().to_owned(),
            app_version: "test".to_owned(),
            plain_http: lafamilia_core::PlainHttp::Loopback,
        };
        let core = Core::open(config, web.clone(), Arc::new(Secrets::default())).unwrap();
        Self {
            _dir: dir,
            core,
            web,
        }
    }

    fn save(&self, draft: RecipeDraft) -> String {
        self.core
            .save_recipe(space(), draft, ADA.to_owned())
            .unwrap()
    }

    fn stock(&self, name: &str, unit: &str, quantity: f64) -> String {
        self.core
            .save_item(
                space(),
                ItemDraft {
                    photo: String::new(),
                    id: String::new(),
                    name: name.to_owned(),
                    unit: unit.to_owned(),
                    quantity,
                    minimum: 0.0,
                    best_before: None,
                    barcode: String::new(),
                    note: String::new(),
                    place: None,
                },
                today(),
            )
            .unwrap()
    }

    fn quantity(&self, item: &str) -> f64 {
        self.core
            .item(space(), item.to_owned(), today())
            .unwrap()
            .quantity
    }

    fn view(&self, id: &str, servings: Option<f64>) -> lafamilia_core::RecipeView {
        self.core
            .recipe(space(), id.to_owned(), servings, today())
            .unwrap()
    }
}

fn lines(lines: &[&str]) -> Vec<IngredientDraft> {
    lines
        .iter()
        .map(|line| IngredientDraft {
            id: String::new(),
            line: (*line).to_owned(),
        })
        .collect()
}

fn recipe(title: &str, ingredients: &[&str], steps: &[&str]) -> RecipeDraft {
    RecipeDraft {
        photo: String::new(),
        id: String::new(),
        title: title.to_owned(),
        note: String::new(),
        servings: 4.0,
        servings_unit: String::new(),
        prep_minutes: 10,
        cook_minutes: 20,
        tags: Vec::new(),
        source: String::new(),
        ingredients: lines(ingredients),
        steps: steps.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn meal(day: &str, slot: MealSlot, recipe: Option<&str>, title: &str) -> MealDraft {
    MealDraft {
        id: String::new(),
        day: day.to_owned(),
        slot,
        recipe: recipe.map(str::to_owned),
        title: title.to_owned(),
        servings: 4.0,
        cook: None,
    }
}

fn invalid(result: Result<impl std::fmt::Debug, CoreError>) -> String {
    match result {
        Err(CoreError::Invalid { reason }) => reason,
        other => panic!("expected an invalid request, got {other:?}"),
    }
}

#[test]
fn a_saved_recipe_reads_back_as_the_lines_that_made_it() {
    let kitchen = Kitchen::new();
    let mut draft = recipe(
        "Pfannkuchen",
        &[
            "250 g Mehl",
            "Für den Guss:",
            "½ Bund Petersilie, gehackt",
            "1 1/2 TL Salz",
            "2-3 Eier (Größe M)",
            "Salz und Pfeffer",
        ],
        &["Teig rühren.", "15 Minuten ruhen lassen."],
    );
    draft.tags = vec!["Süß".to_owned(), "süß".to_owned(), " Pfanne ".to_owned()];
    let id = kitchen.save(draft);

    let first = kitchen.core.recipe_draft(space(), id.clone()).unwrap();
    assert_eq!(first.tags, ["Süß", "Pfanne"]);
    let texts: Vec<&str> = first.ingredients.iter().map(|i| i.line.as_str()).collect();
    assert_eq!(
        texts,
        [
            "250 g Mehl",
            "Für den Guss:",
            "0.5 Bund Petersilie, gehackt",
            "1.5 TL Salz",
            "2-3 Eier, Größe M",
            "Salz und Pfeffer",
        ]
    );
    assert_eq!(first.steps, ["Teig rühren.", "15 Minuten ruhen lassen."]);

    // Reading the lines it gave back changes nothing.
    kitchen
        .core
        .save_recipe(space(), first.clone(), ADA.to_owned())
        .unwrap();
    let second = kitchen.core.recipe_draft(space(), id).unwrap();
    assert_eq!(first, second);
    let ids: Vec<&str> = second.ingredients.iter().map(|i| i.id.as_str()).collect();
    assert!(!ids[0].is_empty() && ids[1].is_empty() && !ids[2].is_empty());
}

#[test]
fn editing_keeps_ingredients_by_id_and_drops_the_ones_left_out() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(recipe(
        "Brot",
        &["500 g Mehl", "1 Würfel Hefe", "1 TL Salz"],
        &["Kneten.", "Backen."],
    ));
    let mut draft = kitchen.core.recipe_draft(space(), id.clone()).unwrap();
    let flour = draft.ingredients[0].id.clone();
    draft.ingredients.remove(1);
    draft.ingredients[0].line = "600 g Mehl".to_owned();
    draft.steps.pop();
    kitchen
        .core
        .save_recipe(space(), draft, ADA.to_owned())
        .unwrap();

    let after = kitchen.core.recipe_draft(space(), id).unwrap();
    assert_eq!(after.ingredients.len(), 2);
    assert_eq!(after.ingredients[0].id, flour);
    assert_eq!(after.ingredients[0].line, "600 g Mehl");
    assert_eq!(after.steps, ["Kneten."]);
}

#[test]
fn a_draft_that_is_not_right_is_refused_before_anything_is_written() {
    let kitchen = Kitchen::new();
    let mut bad = recipe("", &["1 Ei"], &[]);
    assert!(
        invalid(
            kitchen
                .core
                .save_recipe(space(), bad.clone(), ADA.to_owned())
        )
        .contains("title")
    );
    bad.title = "A".to_owned();
    bad.servings = 0.0;
    assert!(
        invalid(
            kitchen
                .core
                .save_recipe(space(), bad.clone(), ADA.to_owned())
        )
        .contains("servings")
    );
    bad.servings = 2.0;
    bad.source = "ftp://example.org/x".to_owned();
    assert!(
        invalid(
            kitchen
                .core
                .save_recipe(space(), bad.clone(), ADA.to_owned())
        )
        .contains("web address")
    );
    bad.source = String::new();
    bad.ingredients = lines(&["1 Ei", ":"]);
    assert!(
        invalid(
            kitchen
                .core
                .save_recipe(space(), bad.clone(), ADA.to_owned())
        )
        .contains("heading")
    );
    bad.ingredients = vec![IngredientDraft {
        id: "nope".to_owned(),
        line: "1 Ei".to_owned(),
    }];
    assert!(
        invalid(
            kitchen
                .core
                .save_recipe(space(), bad.clone(), ADA.to_owned())
        )
        .contains("ingredient")
    );
    bad.ingredients = lines(&["1 Ei"]);
    assert!(invalid(kitchen.core.save_recipe(space(), bad, String::new())).contains("person"));
    assert_eq!(
        kitchen.core.recipes(space(), String::new(), None).unwrap(),
        []
    );
}

#[test]
fn recipes_are_listed_favourites_first_and_found_by_title_tag_or_ingredient() {
    let kitchen = Kitchen::new();
    let mut soup = recipe("Tomatensuppe", &["500 g Tomaten", "1 Zwiebel"], &[]);
    soup.tags = vec!["Suppe".to_owned()];
    let soup = kitchen.save(soup);
    let cake = kitchen.save(recipe("Apfelkuchen", &["3 Äpfel", "200 g Mehl"], &[]));
    let bread = kitchen.save(recipe("Brot", &["500 g Mehl"], &[]));
    kitchen
        .core
        .favourite_recipe(space(), bread.clone(), true)
        .unwrap();
    kitchen.stock("Tomate", "", 4.0);

    let all = kitchen.core.recipes(space(), String::new(), None).unwrap();
    let titles: Vec<&str> = all.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["Brot", "Apfelkuchen", "Tomatensuppe"]);
    assert!(all[0].favourite);
    assert_eq!(all[2].minutes, 30);
    // Four tomatoes may or may not be 500 g, but they are there.
    assert_eq!((all[2].ingredients, all[2].in_stock), (2, 1));

    let ids = |query: &str, tag: Option<&str>| -> Vec<String> {
        kitchen
            .core
            .recipes(space(), query.to_owned(), tag.map(str::to_owned))
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect()
    };
    assert_eq!(ids("suppe", None), std::slice::from_ref(&soup));
    assert_eq!(ids("mehl", None), [bread.clone(), cake.clone()]);
    assert_eq!(ids("mehl äpfel", None), std::slice::from_ref(&cake));
    assert_eq!(ids("", Some("SUPPE")), [soup]);
    assert!(ids("fisch", None).is_empty());
    assert_eq!(kitchen.core.recipe_tags(space()).unwrap(), ["Suppe"]);

    // Tomatoes are at hand, though nobody can say whether four are 500 g.
    let all = kitchen
        .core
        .recipes(space(), "suppe".to_owned(), None)
        .unwrap();
    assert_eq!(all[0].in_stock, 1);
}

#[test]
fn a_recipe_is_scaled_with_fractions_and_says_what_the_inventory_has() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(recipe(
        "Pfannkuchen",
        &[
            "250 g Mehl",
            "1 EL Zucker",
            "2 Eier",
            "300 ml Milch",
            "Butter",
            "Salz und Pfeffer",
            "1 Prise Muskat",
        ],
        &[],
    ));
    kitchen.stock("Mehl", "g", 1000.0);
    kitchen.stock("Eier", "", 1.0);
    kitchen.stock("Milch", "l", 1.0);
    kitchen.stock("Zucker", "g", 500.0);
    kitchen.stock("Butter", "Pck.", 1.0);

    let own = kitchen.view(&id, None);
    assert_eq!(own.servings, 4.0);
    let states: Vec<StockState> = own.ingredients.iter().map(|i| i.stock).collect();
    assert_eq!(
        states,
        [
            StockState::Enough,  // 1000 g for 250 g
            StockState::Unknown, // sugar is in grams, a spoon a volume: not comparable
            StockState::Some,    // 1 egg for 2
            StockState::Enough,  // 1 l for 300 ml
            StockState::Enough,  // no amount asked, there is some
            StockState::Enough,  // salt and pepper are always at hand
            StockState::None,
        ]
    );

    let half = kitchen.view(&id, Some(2.0));
    assert_eq!(half.servings, 2.0);
    assert_eq!(half.ingredients[0].amount.value, Some(125.0));
    assert_eq!(half.ingredients[1].amount.value, Some(0.5));
    assert_eq!(
        (
            half.ingredients[1].amount.whole,
            half.ingredients[1].amount.num,
            half.ingredients[1].amount.den
        ),
        (0, 1, 2)
    );
    assert_eq!(half.ingredients[2].stock, StockState::Enough);

    let large = kitchen.view(&id, Some(24.0));
    assert_eq!(large.ingredients[0].amount.value, Some(1.5));
    assert_eq!(large.ingredients[0].amount.unit, "kg");
    assert_eq!(large.ingredients[3].amount.value, Some(1.8));
    assert_eq!(large.ingredients[3].amount.unit, "l");
    assert_eq!(large.ingredients[4].amount.value, None);
    assert!(
        kitchen
            .core
            .recipe(space(), id, Some(0.0), today())
            .is_err()
    );
}

#[test]
fn an_ingredient_of_another_unit_than_the_inventory_counts_is_unknown() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(recipe("Eintopf", &["200 g Mehl", "1 Dose Tomaten"], &[]));
    kitchen.stock("Mehl", "Pck.", 2.0);
    kitchen.stock("Tomaten", "Dose", 3.0);
    let view = kitchen.view(&id, None);
    assert_eq!(view.ingredients[0].stock, StockState::Unknown);
    assert_eq!(view.ingredients[1].stock, StockState::Enough);
}

#[test]
fn steps_show_where_their_times_are_and_how_long() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(recipe(
        "Braten",
        &["1 kg Fleisch"],
        &[
            "Bei 180 °C 1 Stunde 30 Minuten garen.",
            "Über Nacht ruhen lassen.",
            "🔥 10-12 min braten",
        ],
    ));
    let view = kitchen.view(&id, None);
    let first = &view.steps[0].timers;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].seconds, 5400);
    let text: Vec<u16> = view.steps[0].text.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&text[first[0].start as usize..first[0].end as usize]).unwrap(),
        "1 Stunde 30 Minuten"
    );
    assert!(view.steps[1].timers.is_empty());
    assert_eq!(
        (
            view.steps[2].timers[0].seconds,
            view.steps[2].timers[0].seconds_to
        ),
        (600, Some(720))
    );
}

#[test]
fn the_meal_plan_lists_a_range_by_day_and_slot_and_moves_meals() {
    let kitchen = Kitchen::new();
    let soup = kitchen.save(recipe("Suppe", &["1 Zwiebel"], &[]));
    let core = &kitchen.core;
    let dinner = core
        .save_meal(
            space(),
            meal("2026-12-22", MealSlot::Dinner, Some(&soup), ""),
        )
        .unwrap();
    let breakfast = core
        .save_meal(
            space(),
            meal("2026-12-22", MealSlot::Breakfast, None, "Müsli"),
        )
        .unwrap();
    let later = core
        .save_meal(space(), meal("2026-12-30", MealSlot::Lunch, None, "Reste"))
        .unwrap();

    let week = core
        .meals(space(), "2026-12-21".into(), "2026-12-27".into())
        .unwrap();
    let got: Vec<(&str, &str, MealSlot, u32)> = week
        .iter()
        .map(|m| (m.id.as_str(), m.title.as_str(), m.slot, m.minutes))
        .collect();
    assert_eq!(
        got,
        [
            (breakfast.as_str(), "Müsli", MealSlot::Breakfast, 0),
            (dinner.as_str(), "Suppe", MealSlot::Dinner, 30),
        ]
    );
    assert_eq!(week[1].recipe.as_deref(), Some(soup.as_str()));
    assert!(!week[1].done);

    core.move_meal(space(), later.clone(), "2026-12-26".into(), MealSlot::Snack)
        .unwrap();
    let week = core
        .meals(space(), "2026-12-21".into(), "2026-12-27".into())
        .unwrap();
    assert_eq!(week.len(), 3);
    assert_eq!(
        (week[2].day.as_str(), week[2].slot),
        ("2026-12-26", MealSlot::Snack)
    );

    core.delete_meal(space(), breakfast).unwrap();
    assert_eq!(
        core.meals(space(), "2026-12-21".into(), "2026-12-27".into())
            .unwrap()
            .len(),
        2
    );

    assert!(
        invalid(core.meals(space(), "2026-12-27".into(), "2026-12-21".into())).contains("range")
    );
    assert!(
        invalid(core.save_meal(space(), meal("2026-12-22", MealSlot::Lunch, None, "")))
            .contains("title")
    );
    assert!(
        invalid(core.save_meal(space(), meal("morgen", MealSlot::Lunch, None, "x")))
            .contains("day")
    );
    assert!(
        invalid(core.save_meal(
            space(),
            meal("2026-12-22", MealSlot::Lunch, Some("nope"), "")
        ))
        .contains("recipe")
    );
    let mut zero = meal("2026-12-22", MealSlot::Lunch, None, "x");
    zero.servings = 0.0;
    assert!(invalid(core.save_meal(space(), zero)).contains("servings"));
}

#[test]
fn deleting_a_recipe_keeps_the_meals_that_planned_it_under_its_title() {
    let kitchen = Kitchen::new();
    let soup = kitchen.save(recipe("Suppe", &["1 Zwiebel"], &["Kochen."]));
    kitchen
        .core
        .save_meal(
            space(),
            meal("2026-12-22", MealSlot::Dinner, Some(&soup), ""),
        )
        .unwrap();
    kitchen.core.delete_recipe(space(), soup.clone()).unwrap();
    let meals = kitchen
        .core
        .meals(space(), "2026-12-22".into(), "2026-12-22".into())
        .unwrap();
    assert_eq!(
        (meals[0].title.as_str(), meals[0].recipe.clone()),
        ("Suppe", None)
    );
    assert!(kitchen.core.recipe_draft(space(), soup).is_err());
}

#[test]
fn what_is_missing_adds_the_needs_up_and_takes_the_inventory_off() {
    let kitchen = Kitchen::new();
    let cake = kitchen.save(recipe(
        "Kuchen",
        &[
            "300 g Mehl",
            "3 Eier",
            "250 ml Vollmilch",
            "Salz",
            "Butter",
            "1 EL Öl",
        ],
        &[],
    ));
    let bread = kitchen.save(recipe(
        "Brot",
        &[
            "0.5 kg Mehl",
            "2 Eier",
            "100 ml Kokosmilch",
            "Salz und Pfeffer",
            "2 EL Öl",
            "Butter",
        ],
        &[],
    ));
    let flour = kitchen.stock("Mehl", "g", 500.0);
    kitchen.stock("Eier", "", 2.0);
    kitchen.stock("Milch", "l", 0.25);
    kitchen.stock("Wasser", "l", 5.0);
    let needs = vec![
        Need {
            recipe: cake.clone(),
            servings: 4.0,
        },
        Need {
            recipe: bread.clone(),
            servings: 8.0,
        },
    ];
    let missing = kitchen.core.missing(space(), needs, today()).unwrap();
    let got: Vec<(&str, Option<f64>, &str)> = missing
        .iter()
        .map(|m| (m.name.as_str(), m.quantity, m.unit.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("Butter", None, ""),
            // 3 + 4 eggs, 2 in stock.
            ("Eier", Some(5.0), ""),
            ("Kokosmilch", Some(200.0), "ml"),
            // 300 g + 1000 g, 500 g in stock.
            ("Mehl", Some(800.0), "g"),
            // 1 EL + 4 EL of oil, none in stock: added in tablespoons.
            ("Öl", Some(5.0), "EL"),
        ]
    );
    assert_eq!(missing[3].item.as_deref(), Some(flour.as_str()));
    assert_eq!(missing[0].item, None);
    // The milk is enough for the cake and does not stand in for coconut milk.
    assert!(!missing.iter().any(|m| m.name == "Vollmilch"));

    // Butter in stock, in any amount, covers an ingredient with none.
    kitchen.stock("Butter", "Pck.", 1.0);
    let again = kitchen
        .core
        .missing(
            space(),
            vec![Need {
                recipe: cake,
                servings: 4.0,
            }],
            today(),
        )
        .unwrap();
    assert!(!again.iter().any(|m| m.name == "Butter"));
    assert!(
        kitchen
            .core
            .missing(
                space(),
                vec![Need {
                    recipe: "x".into(),
                    servings: 1.0
                }],
                today()
            )
            .is_err()
    );
}

#[test]
fn units_of_one_dimension_are_added_up_in_grams_or_millilitres() {
    let kitchen = Kitchen::new();
    let a = kitchen.save(recipe("A", &["2 EL Öl", "1 kg Zucker"], &[]));
    let b = kitchen.save(recipe("B", &["100 ml Öl", "250 g Zucker"], &[]));
    let missing = kitchen
        .core
        .missing(
            space(),
            vec![
                Need {
                    recipe: a,
                    servings: 4.0,
                },
                Need {
                    recipe: b,
                    servings: 4.0,
                },
            ],
            today(),
        )
        .unwrap();
    let got: Vec<(&str, Option<f64>, &str)> = missing
        .iter()
        .map(|m| (m.name.as_str(), m.quantity, m.unit.as_str()))
        .collect();
    assert_eq!(
        got,
        [("Öl", Some(130.0), "ml"), ("Zucker", Some(1250.0), "g")]
    );
}

#[test]
fn cooking_proposes_what_to_take_and_books_what_is_confirmed() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(recipe(
        "Pfannkuchen",
        &[
            "250 g Mehl",
            "2 Eier",
            "300 ml Milch",
            "Salz",
            "1 Dose Mais",
            "100 g Reis",
        ],
        &[],
    ));
    let flour = kitchen.stock("Mehl", "kg", 1.0);
    let eggs = kitchen.stock("Eier", "", 1.0);
    let milk = kitchen.stock("Milch", "l", 2.0);
    kitchen.stock("Reis", "Pck.", 1.0);
    kitchen.stock("Mais", "Pck.", 1.0);
    let plan = kitchen
        .core
        .save_meal(space(), meal("2026-12-21", MealSlot::Dinner, Some(&id), ""))
        .unwrap();

    let takes = kitchen
        .core
        .takes(space(), id.clone(), 4.0, today())
        .unwrap();
    let got: Vec<(&str, f64, &str, f64)> = takes
        .iter()
        .map(|t| (t.name.as_str(), t.quantity, t.unit.as_str(), t.have))
        .collect();
    assert_eq!(
        got,
        [
            ("Mehl", 0.25, "kg", 1.0),
            // Two eggs are asked, one is there.
            ("Eier", 1.0, "", 1.0),
            ("Milch", 0.3, "l", 2.0),
        ]
    );
    let doubled = kitchen
        .core
        .takes(space(), id.clone(), 8.0, today())
        .unwrap();
    assert_eq!(doubled[0].quantity, 0.5);

    // More than there is: nothing is written.
    let too_many = vec![Take {
        item: eggs.clone(),
        quantity: 2.0,
    }];
    assert!(
        invalid(kitchen.core.cook(
            space(),
            id.clone(),
            4.0,
            ADA.into(),
            today(),
            Some(plan.clone()),
            too_many
        ))
        .contains("not that many")
    );
    assert_eq!(
        kitchen
            .core
            .recipe(space(), id.clone(), None, today())
            .unwrap()
            .cooked,
        0
    );
    assert!(
        !kitchen
            .core
            .meals(space(), "2026-12-21".into(), "2026-12-21".into())
            .unwrap()[0]
            .done
    );

    let confirmed = takes
        .iter()
        .map(|t| Take {
            item: t.item.clone(),
            quantity: t.quantity,
        })
        .collect();
    kitchen
        .core
        .cook(
            space(),
            id.clone(),
            4.0,
            ADA.into(),
            today(),
            Some(plan),
            confirmed,
        )
        .unwrap();
    assert_eq!(kitchen.quantity(&flour), 0.75);
    assert_eq!(kitchen.quantity(&eggs), 0.0);
    assert_eq!(kitchen.quantity(&milk), 1.7);
    let view = kitchen.view(&id, None);
    assert_eq!(view.cooked, 1);
    assert!(view.last_cooked.is_some());
    assert!(
        kitchen
            .core
            .meals(space(), "2026-12-21".into(), "2026-12-21".into())
            .unwrap()[0]
            .done
    );
    let card = &kitchen.core.recipes(space(), String::new(), None).unwrap()[0];
    assert_eq!(card.cooked, 1);

    // Cooking without taking anything still counts.
    kitchen
        .core
        .cook(
            space(),
            id.clone(),
            2.0,
            ADA.into(),
            today(),
            None,
            Vec::new(),
        )
        .unwrap();
    assert_eq!(kitchen.view(&id, None).cooked, 2);
    assert!(
        kitchen
            .core
            .cook(
                space(),
                id,
                2.0,
                ADA.into(),
                today(),
                Some("nope".into()),
                Vec::new()
            )
            .is_err()
    );
}

const PAGE: &str = r#"<html><head>
<script type="application/ld+json">
{"@context":"https://schema.org","@graph":[{"@type":"WebSite","name":"Kochen"},
{"@type":"Recipe","name":"Spaghetti Bolognese","recipeYield":"4 Portionen","prepTime":"PT15M","totalTime":"PT1H",
 "keywords":"Pasta, Hackfleisch","recipeIngredient":["500 g Hackfleisch","8 oz canned tomatoes","1 cup stock","2 Zwiebeln, fein gehackt"],
 "recipeInstructions":[{"@type":"HowToStep","text":"Zwiebeln anbraten."},{"@type":"HowToStep","text":"45 Minuten köcheln."}]}]}
</script></head><body></body></html>"#;

#[tokio::test]
async fn a_recipe_page_becomes_a_draft_in_metric_units() {
    let kitchen = Kitchen::new();
    kitchen.web.page("https://example.org/bolognese", PAGE);

    // A plain http address is upgraded; the request carries no credentials.
    let draft = kitchen
        .core
        .import_recipe("http://example.org/bolognese".to_owned())
        .await
        .unwrap();
    assert_eq!(draft.title, "Spaghetti Bolognese");
    assert_eq!(draft.source, "https://example.org/bolognese");
    assert_eq!(
        (draft.servings, draft.prep_minutes, draft.cook_minutes),
        (4.0, 15, 45)
    );
    assert_eq!(draft.tags, ["Pasta", "Hackfleisch"]);
    let texts: Vec<&str> = draft.ingredients.iter().map(|i| i.line.as_str()).collect();
    assert_eq!(
        texts,
        [
            "500 g Hackfleisch",
            "225 g canned tomatoes",
            "240 ml stock",
            "2 Zwiebeln, fein gehackt"
        ]
    );
    assert_eq!(draft.steps.len(), 2);
    let sent = kitchen.web.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "GET");
    let names: Vec<String> = sent[0]
        .headers
        .iter()
        .map(|h| h.name.to_lowercase())
        .collect();
    assert!(names.contains(&"accept".to_owned()));
    assert!(!names.iter().any(|n| n == "authorization" || n == "cookie"));
    drop(sent);

    // The draft saves as it is.
    let id = kitchen.save(draft);
    assert_eq!(kitchen.view(&id, None).ingredients.len(), 4);
}

#[tokio::test]
async fn redirects_are_followed_up_to_five_and_only_to_https() {
    let kitchen = Kitchen::new();
    let web = &kitchen.web;
    web.page("https://example.org/final", PAGE);
    web.serve("https://example.org/a", 301, &[("location", "/b")], b"");
    web.serve(
        "https://example.org/b",
        302,
        &[("Location", "https://example.org/final")],
        b"",
    );
    let draft = kitchen
        .core
        .import_recipe("https://example.org/a".into())
        .await
        .unwrap();
    assert_eq!(draft.source, "https://example.org/a");
    assert_eq!(
        web.asked(),
        [
            "https://example.org/a",
            "https://example.org/b",
            "https://example.org/final"
        ]
    );

    for n in 0..6 {
        web.serve(
            &format!("https://example.org/loop{n}"),
            307,
            &[("location", &format!("https://example.org/loop{}", n + 1))],
            b"",
        );
    }
    web.page("https://example.org/loop6", PAGE);
    let reason = invalid(
        kitchen
            .core
            .import_recipe("https://example.org/loop0".into())
            .await,
    );
    assert!(reason.contains("too many"), "{reason}");
    assert!(
        kitchen
            .core
            .import_recipe("https://example.org/loop1".into())
            .await
            .is_ok()
    );

    web.serve(
        "https://example.org/down",
        302,
        &[("location", "http://example.org/final")],
        b"",
    );
    assert_eq!(
        kitchen
            .core
            .import_recipe("https://example.org/down".into())
            .await
            .unwrap_err(),
        CoreError::Insecure
    );
    web.serve(
        "https://example.org/inside",
        302,
        &[("location", "https://192.168.0.1/admin")],
        b"",
    );
    let before = web.asked().len();
    assert!(matches!(
        kitchen
            .core
            .import_recipe("https://example.org/inside".into())
            .await,
        Err(CoreError::Invalid { .. })
    ));
    assert_eq!(web.asked().len(), before + 1, "the device was not asked");
}

#[tokio::test]
async fn addresses_of_devices_and_other_schemes_are_refused_without_a_request() {
    let kitchen = Kitchen::new();
    for address in [
        "https://127.0.0.1/rezept",
        "https://192.168.1.20:8123/",
        "https://localhost/x",
        "https://[::1]/",
        "https://nas/x",
        "https://user:pw@example.org/x",
    ] {
        assert!(
            matches!(
                kitchen.core.import_recipe(address.into()).await,
                Err(CoreError::Invalid { .. })
            ),
            "{address}"
        );
    }
    for address in ["ftp://example.org/x", "kein recipe", ""] {
        assert_eq!(
            kitchen
                .core
                .import_recipe(address.into())
                .await
                .unwrap_err(),
            CoreError::BadAddress,
            "{address}"
        );
    }
    assert!(kitchen.web.asked().is_empty());
}

#[tokio::test]
async fn pages_that_are_no_recipe_say_why() {
    let kitchen = Kitchen::new();
    let web = &kitchen.web;
    web.page(
        "https://example.org/blog",
        "<html><body>Hallo</body></html>",
    );
    assert_eq!(
        invalid(
            kitchen
                .core
                .import_recipe("https://example.org/blog".into())
                .await
        ),
        "no recipe found on this page"
    );
    web.serve("https://example.org/gone", 404, &[], b"");
    assert!(
        invalid(
            kitchen
                .core
                .import_recipe("https://example.org/gone".into())
                .await
        )
        .contains("404")
    );
    web.serve(
        "https://example.org/pic.jpg",
        200,
        &[("content-type", "image/jpeg")],
        b"\xff\xd8",
    );
    assert!(
        invalid(
            kitchen
                .core
                .import_recipe("https://example.org/pic.jpg".into())
                .await
        )
        .contains("not a web page")
    );
    web.serve(
        "https://example.org/big",
        200,
        &[("content-type", "text/html")],
        &vec![b'a'; 4 * 1024 * 1024 + 1],
    );
    assert!(
        invalid(
            kitchen
                .core
                .import_recipe("https://example.org/big".into())
                .await
        )
        .contains("4 MB")
    );
    web.serve("https://example.org/loop", 302, &[], b"");
    assert!(
        invalid(
            kitchen
                .core
                .import_recipe("https://example.org/loop".into())
                .await
        )
        .contains("nowhere")
    );
    assert!(matches!(
        kitchen
            .core
            .import_recipe("https://example.org/unknown".into())
            .await,
        Err(CoreError::Offline { .. })
    ));
}

#[tokio::test]
async fn a_page_in_latin_1_keeps_its_umlauts() {
    let kitchen = Kitchen::new();
    let page = PAGE.replace("Spaghetti Bolognese", "Käsespätzle");
    let bytes: Vec<u8> = page.chars().map(|c| c as u8).collect();
    kitchen.web.serve(
        "https://example.org/spaetzle",
        200,
        &[("Content-Type", "text/html; charset=ISO-8859-1")],
        &bytes,
    );
    let draft = kitchen
        .core
        .import_recipe("https://example.org/spaetzle".into())
        .await
        .unwrap();
    assert_eq!(draft.title, "Käsespätzle");
}

const PHOTO: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn a_recipe_carries_a_photo_which_an_edit_keeps_and_can_replace() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(RecipeDraft {
        photo: PHOTO.to_owned(),
        ..recipe("Käsekuchen", &["500 g Quark"], &["Backen."])
    });
    assert_eq!(kitchen.view(&id, None).photo, PHOTO);
    let card = &kitchen.core.recipes(space(), String::new(), None).unwrap()[0];
    assert_eq!(card.photo, PHOTO);

    // Editing from the draft brings the photo back unchanged.
    let mut draft = kitchen.core.recipe_draft(space(), id.clone()).unwrap();
    assert_eq!(draft.photo, PHOTO);
    draft.title = "Käsekuchen mit Rosinen".to_owned();
    kitchen.save(draft.clone());
    assert_eq!(kitchen.view(&id, None).photo, PHOTO);

    let other = "f".repeat(64);
    draft.photo.clone_from(&other);
    kitchen.save(draft.clone());
    assert_eq!(kitchen.view(&id, None).photo, other);
    draft.photo = String::new();
    kitchen.save(draft);
    assert_eq!(kitchen.view(&id, None).photo, "");
}

#[test]
fn a_recipe_without_a_photo_writes_no_field_for_it_and_a_bad_name_is_refused() {
    let kitchen = Kitchen::new();
    let id = kitchen.save(recipe("Brot", &["500 g Mehl"], &[]));
    let record = kitchen
        .core
        .records(space())
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert!(!record.fields_json.contains("photo"));
    for bad in ["x", "ABCDEF", "../../etc/passwd", &PHOTO.to_uppercase()] {
        let result = kitchen.core.save_recipe(
            space(),
            RecipeDraft {
                photo: bad.to_owned(),
                ..recipe("Brot", &[], &[])
            },
            ADA.to_owned(),
        );
        assert!(matches!(result, Err(CoreError::Invalid { .. })), "{bad}");
    }
}
