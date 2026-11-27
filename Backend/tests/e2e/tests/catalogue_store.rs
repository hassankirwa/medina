//! Postgres catalogue store (increment 2a.6): each command is one transaction that applies
//! the application's rules under a row lock. Drafts are built through the application's
//! input validation, as the API will do.

use medina_application::AppError;
use medina_application::catalogue::{
    BrandInput, CatalogueInput, ContentsInput, FormulationIngredientInput, FormulationInput,
    IngredientInput, ManufacturerInput, ProductInput, SkuInput, StrengthInput,
};
use medina_application::context::{Actor, CommandMeta, IdempotencyKey, Page};
use medina_application::ports::catalogue::{
    CatalogueRecord, CatalogueStore, FlagResolution, RecordRef, ReviewRequest,
};
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::shared::ids::{
    BrandId, FormulationId, IngredientId, ManufacturerId, OrganizationId, ProductId, UserId,
};
use medina_e2e::World;
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;
use uuid::Uuid;

type Result<T> = std::result::Result<T, AppError>;

struct Catalogue {
    pool: PgPool,
    store: PgDirectory,
    org: OrganizationId,
    other_org: OrganizationId,
    /// Drafts and submits.
    maker: UserId,
    /// Edits drafts someone else started.
    editor: UserId,
    /// Approves.
    checker: UserId,
}

impl Catalogue {
    async fn new(pool: PgPool) -> Self {
        let world = World::new(pool.clone()).await;
        let mut users = Vec::new();
        for email in [
            "maker@example.test",
            "editor@example.test",
            "checker@example.test",
        ] {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, $2, $2)")
                .bind(id)
                .bind(email)
                .execute(&pool)
                .await
                .expect("test setup query");
            users.push(UserId::from_uuid(id));
        }
        Self {
            pool,
            store: world.directory.clone(),
            org: world.org.id,
            other_org: world.other_org.id,
            maker: users[0],
            editor: users[1],
            checker: users[2],
        }
    }

    fn meta(&self, user: UserId, key: Option<&str>) -> CommandMeta {
        CommandMeta {
            organization_id: self.org,
            actor: Actor::User {
                user_id: user,
                session_id: None,
            },
            request_id: None,
            idempotency: key.map(|k| IdempotencyKey {
                key: k.to_owned(),
                // SHA-256 hex length; the body is not hashed in these store-level tests.
                request_hash: "a".repeat(64),
            }),
        }
    }

    async fn create(&self, user: UserId, input: CatalogueInput) -> Result<CatalogueRecord> {
        let draft = input.validate()?;
        let key = Uuid::now_v7().to_string();
        self.store
            .create_draft(&self.meta(user, Some(&key)), &draft)
            .await
    }

    async fn edit(
        &self,
        user: UserId,
        target: RecordRef,
        version: i32,
        input: CatalogueInput,
    ) -> Result<CatalogueRecord> {
        let draft = input.validate()?;
        self.store
            .update_draft(&self.meta(user, None), target, version, &draft)
            .await
    }

    async fn step(
        &self,
        user: UserId,
        target: RecordRef,
        action: ReviewAction,
        comment: Option<&str>,
    ) -> Result<CatalogueRecord> {
        let request = ReviewRequest {
            actor: user,
            action,
            comment: comment.map(str::to_owned),
        };
        let key = Uuid::now_v7().to_string();
        self.store
            .review(&self.meta(user, Some(&key)), target, &request)
            .await
    }

    /// Maker submits, checker approves.
    async fn approve(&self, target: RecordRef) {
        self.step(self.maker, target, ReviewAction::Submit, None)
            .await
            .expect("submit");
        self.step(self.checker, target, ReviewAction::Approve, None)
            .await
            .expect("approve");
    }

    async fn ingredient(&self, name: &str) -> IngredientId {
        let input = CatalogueInput::Ingredient(IngredientInput { name: name.into() });
        match self.create(self.maker, input).await.expect("ingredient") {
            CatalogueRecord::Ingredient(i) => i.id,
            other => panic!("unexpected record {other:?}"),
        }
    }

    async fn manufacturer(&self, name: &str) -> ManufacturerId {
        let input = CatalogueInput::Manufacturer(ManufacturerInput {
            name: name.into(),
            country_code: Some("KE".into()),
        });
        match self.create(self.maker, input).await.expect("manufacturer") {
            CatalogueRecord::Manufacturer(m) => m.id,
            other => panic!("unexpected record {other:?}"),
        }
    }

    async fn formulation(&self, rows: &[(IngredientId, &str)]) -> FormulationId {
        match self
            .create(self.maker, tablet(rows))
            .await
            .expect("formulation")
        {
            CatalogueRecord::Formulation(f) => f.id,
            other => panic!("unexpected record {other:?}"),
        }
    }

    async fn medicine(
        &self,
        formulation: FormulationId,
        manufacturer: ManufacturerId,
        brand: Option<BrandId>,
    ) -> Result<CatalogueRecord> {
        self.create(
            self.maker,
            CatalogueInput::Product(medicine(formulation, manufacturer, brand)),
        )
        .await
    }

    /// An approved Amoxicillin 500 mg tablet by an approved manufacturer.
    async fn approved_parents(&self) -> (FormulationId, ManufacturerId) {
        let amoxicillin = self.ingredient("Amoxicillin").await;
        self.approve(RecordRef::Ingredient(amoxicillin)).await;
        let formulation = self.formulation(&[(amoxicillin, "500")]).await;
        self.approve(RecordRef::Formulation(formulation)).await;
        let manufacturer = self.manufacturer("Cosmos").await;
        self.approve(RecordRef::Manufacturer(manufacturer)).await;
        (formulation, manufacturer)
    }

    async fn count(&self, sql: &str, id: Uuid) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .expect("count query")
    }
}

fn mg(amount: &str) -> StrengthInput {
    StrengthInput {
        amount: amount.into(),
        unit: "mg".into(),
        per_amount: None,
        per_unit: None,
    }
}

fn tablet(rows: &[(IngredientId, &str)]) -> CatalogueInput {
    CatalogueInput::Formulation(FormulationInput {
        ingredients: rows
            .iter()
            .map(|(id, amount)| FormulationIngredientInput {
                ingredient_id: *id,
                strength: mg(amount),
            })
            .collect(),
        dosage_form: "tablet".into(),
        route: "oral".into(),
        release_type: "immediate".into(),
    })
}

fn medicine(
    formulation: FormulationId,
    manufacturer: ManufacturerId,
    brand: Option<BrandId>,
) -> ProductInput {
    ProductInput {
        kind: "medicine".into(),
        formulation_id: Some(formulation),
        manufacturer_id: Some(manufacturer),
        brand_id: brand,
        device_attributes: None,
        name: None,
        original_label: None,
        atc_code: None,
    }
}

fn product_id(record: &CatalogueRecord) -> ProductId {
    match record {
        CatalogueRecord::Product(p) => p.id,
        other => panic!("unexpected record {other:?}"),
    }
}

fn code_of<T: std::fmt::Debug>(result: Result<T>) -> &'static str {
    match result {
        Err(AppError::Precondition { code, .. }) => code,
        Err(AppError::SelfApproval) => "SELF_APPROVAL",
        Err(AppError::VersionConflict) => "VERSION_CONFLICT",
        Err(AppError::InvalidState(_)) => "INVALID_STATE",
        Err(AppError::IdempotencyConflict) => "IDEMPOTENCY_CONFLICT",
        Err(AppError::Duplicate { code, .. }) => code,
        Err(AppError::NotFound(_)) => "NOT_FOUND",
        Err(AppError::Validation(fields)) => {
            assert_eq!(fields.len(), 1);
            Box::leak(fields[0].field.clone().into_boxed_str())
        }
        other => panic!("expected an error, got {other:?}"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_medicine_moves_from_draft_to_approved_with_history(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let amoxicillin = c.ingredient("Amoxicillin").await;
    let clavulanate = c.ingredient("Clavulanic acid").await;
    let formulation = c
        .formulation(&[(amoxicillin, "500"), (clavulanate, "125")])
        .await;
    let target = RecordRef::Formulation(formulation);

    c.step(c.maker, target, ReviewAction::Submit, None)
        .await
        .unwrap();
    // Maker cannot approve; ingredients are still drafts.
    assert_eq!(
        code_of(c.step(c.maker, target, ReviewAction::Approve, None).await),
        "SELF_APPROVAL"
    );
    assert_eq!(
        code_of(c.step(c.checker, target, ReviewAction::Approve, None).await),
        "INCOMPLETE_RECORD"
    );
    c.approve(RecordRef::Ingredient(amoxicillin)).await;
    c.approve(RecordRef::Ingredient(clavulanate)).await;

    let approved = c
        .step(c.checker, target, ReviewAction::Approve, None)
        .await
        .unwrap();
    let CatalogueRecord::Formulation(f) = approved else {
        panic!("expected a formulation");
    };
    assert_eq!(f.state.status, CatalogueStatus::Approved);
    assert_eq!(f.state.submitted_by, Some(c.maker));
    assert_eq!(f.state.approved_by, Some(c.checker));
    // Entered order, not ID order.
    assert_eq!(
        f.display_label,
        "Amoxicillin 500 mg + Clavulanic acid 125 mg tablet"
    );
    assert_eq!(f.ingredients[0].ingredient_id, amoxicillin);

    let reviews = c
        .count(
            "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1",
            formulation.as_uuid(),
        )
        .await;
    assert_eq!(reviews, 2, "submit and approve");
    let audits = c
        .count(
            "SELECT count(*) FROM audit_events WHERE object_id = $1 AND action LIKE 'catalogue.formulation.%'",
            formulation.as_uuid(),
        )
        .await;
    assert_eq!(audits, 3, "created, submitted, approved");

    // Deactivation needs a reason and is final.
    assert!(matches!(
        c.step(c.checker, target, ReviewAction::Deactivate, None)
            .await,
        Err(AppError::Validation(_))
    ));
    c.step(
        c.checker,
        target,
        ReviewAction::Deactivate,
        Some("withdrawn"),
    )
    .await
    .unwrap();
    assert_eq!(
        code_of(c.step(c.maker, target, ReviewAction::Submit, None).await),
        "INVALID_STATE"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn anyone_who_edited_a_record_cannot_approve_it(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let id = c.ingredient("Amoxcillin").await;
    let target = RecordRef::Ingredient(id);
    // The editor fixes the typo, then the maker edits last and submits: the editor is no
    // longer `updated_by` or `submitted_by`, but is still a maker.
    let fix = |name: &str| CatalogueInput::Ingredient(IngredientInput { name: name.into() });
    c.edit(c.editor, target, 1, fix("Amoxicillin"))
        .await
        .unwrap();
    c.edit(c.maker, target, 2, fix("Amoxicillin "))
        .await
        .unwrap();
    c.step(c.maker, target, ReviewAction::Submit, None)
        .await
        .unwrap();
    assert_eq!(
        code_of(c.step(c.editor, target, ReviewAction::Approve, None).await),
        "SELF_APPROVAL"
    );
    c.step(c.checker, target, ReviewAction::Approve, None)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn rejection_returns_a_draft_with_the_reason_on_record(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let id = c.ingredient("Amoxicillin").await;
    let target = RecordRef::Ingredient(id);
    c.step(c.maker, target, ReviewAction::Submit, None)
        .await
        .unwrap();
    // Under review the record is frozen.
    let edit = CatalogueInput::Ingredient(IngredientInput {
        name: "Amoxicillin trihydrate".into(),
    });
    assert_eq!(
        code_of(c.edit(c.maker, target, 2, edit.clone()).await),
        "INVALID_STATE"
    );
    let rejected = c
        .step(c.checker, target, ReviewAction::Reject, Some("use the INN"))
        .await
        .unwrap();
    assert_eq!(rejected.state().status, CatalogueStatus::Draft);
    assert_eq!(rejected.state().submitted_by, None);
    let comment: String = sqlx::query_scalar(
        "SELECT comment FROM catalogue_reviews WHERE entity_id = $1 AND action = 'reject'",
    )
    .bind(id.as_uuid())
    .fetch_one(&c.pool)
    .await
    .unwrap();
    assert_eq!(comment, "use the INN");
    // Editable again, at the version the reject produced.
    c.edit(c.maker, target, rejected.state().version, edit)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn edits_check_the_version_and_replace_ingredient_rows(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let a = c.ingredient("Paracetamol").await;
    let b = c.ingredient("Caffeine").await;
    let formulation = c.formulation(&[(a, "500")]).await;
    let target = RecordRef::Formulation(formulation);

    assert_eq!(
        code_of(c.edit(c.maker, target, 7, tablet(&[(a, "500")])).await),
        "VERSION_CONFLICT"
    );
    let edited = c
        .edit(c.maker, target, 1, tablet(&[(a, "500"), (b, "65")]))
        .await
        .unwrap();
    let CatalogueRecord::Formulation(f) = edited else {
        panic!("expected a formulation");
    };
    assert_eq!(f.state.version, 2);
    assert_eq!(
        f.display_label,
        "Paracetamol 500 mg + Caffeine 65 mg tablet"
    );
    assert_eq!(
        c.count(
            "SELECT count(*) FROM formulation_ingredients WHERE formulation_id = $1",
            formulation.as_uuid()
        )
        .await,
        2
    );
    let missing = IngredientId::new();
    assert_eq!(
        code_of(c.edit(c.maker, target, 2, tablet(&[(missing, "1")])).await),
        "NOT_FOUND"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn creates_are_idempotent_per_key(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let draft = CatalogueInput::Ingredient(IngredientInput {
        name: "Metformin".into(),
    })
    .validate()
    .unwrap();
    let meta = c.meta(c.maker, Some("create-metformin"));
    let first = c.store.create_draft(&meta, &draft).await.unwrap();
    let replay = c.store.create_draft(&meta, &draft).await.unwrap();
    assert_eq!(first, replay);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ingredients WHERE name = 'Metformin'")
        .fetch_one(&c.pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);

    let mut other_body = meta.clone();
    if let Some(key) = other_body.idempotency.as_mut() {
        key.request_hash = "b".repeat(64);
    }
    assert_eq!(
        code_of(c.store.create_draft(&other_body, &draft).await),
        "IDEMPOTENCY_CONFLICT"
    );
    // Without the key, the same name is a duplicate, not a replay.
    assert_eq!(
        code_of(
            c.create(
                c.maker,
                CatalogueInput::Ingredient(IngredientInput {
                    name: "METFORMIN".into()
                })
            )
            .await
        ),
        "DUPLICATE_CODE"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicates_are_flagged_and_need_a_checkers_answer(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let (formulation, manufacturer) = c.approved_parents().await;
    let original = product_id(&c.medicine(formulation, manufacturer, None).await.unwrap());
    let copy = product_id(&c.medicine(formulation, manufacturer, None).await.unwrap());

    let flags = c
        .store
        .list_duplicate_flags(c.org, RecordRef::Product(copy))
        .await
        .unwrap();
    assert_eq!(flags.len(), 1);
    let flag = &flags[0];
    assert_eq!(
        (flag.entity_id, flag.candidate_id),
        (copy.as_uuid(), original.as_uuid())
    );

    // The flag sits on the copy only.
    c.approve(RecordRef::Product(original)).await;
    let copy_ref = RecordRef::Product(copy);
    c.step(c.maker, copy_ref, ReviewAction::Submit, None)
        .await
        .unwrap();
    assert_eq!(
        code_of(
            c.step(c.checker, copy_ref, ReviewAction::Approve, None)
                .await
        ),
        "DUPLICATE_UNRESOLVED"
    );

    let answer = |actor, resolution| FlagResolution {
        actor,
        resolution,
        note: None,
    };
    assert_eq!(
        code_of(
            c.store
                .resolve_duplicate_flag(
                    &c.meta(c.maker, None),
                    flag.id,
                    1,
                    &answer(c.maker, DuplicateResolution::NotDuplicate),
                )
                .await
        ),
        "SELF_APPROVAL"
    );
    let resolved = c
        .store
        .resolve_duplicate_flag(
            &c.meta(c.checker, None),
            flag.id,
            1,
            &answer(c.checker, DuplicateResolution::NotDuplicate),
        )
        .await
        .unwrap();
    assert_eq!(resolved.resolution, DuplicateResolution::NotDuplicate);
    assert_eq!(resolved.resolved_by, Some(c.checker));
    c.step(c.checker, copy_ref, ReviewAction::Approve, None)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn editing_a_draft_away_from_its_twin_clears_the_flag(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let (formulation, manufacturer) = c.approved_parents().await;
    c.medicine(formulation, manufacturer, None).await.unwrap();
    let copy = c.medicine(formulation, manufacturer, None).await.unwrap();
    let target = RecordRef::Product(product_id(&copy));
    let other_maker = c.manufacturer("Dawa").await;
    c.edit(
        c.maker,
        target,
        1,
        CatalogueInput::Product(medicine(formulation, other_maker, None)),
    )
    .await
    .unwrap();
    assert!(
        c.store
            .list_duplicate_flags(c.org, target)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_brand_belongs_to_its_manufacturer(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let (formulation, manufacturer) = c.approved_parents().await;
    let elsewhere = c.manufacturer("Dawa").await;
    let brand = match c
        .create(
            c.maker,
            CatalogueInput::Brand(BrandInput {
                name: "Amoxil".into(),
                manufacturer_id: Some(elsewhere),
            }),
        )
        .await
        .unwrap()
    {
        CatalogueRecord::Brand(b) => b.id,
        other => panic!("unexpected record {other:?}"),
    };
    assert_eq!(
        code_of(c.medicine(formulation, manufacturer, Some(brand)).await),
        "brand_id"
    );
    let product = c
        .medicine(formulation, elsewhere, Some(brand))
        .await
        .unwrap();
    let CatalogueRecord::Product(p) = &product else {
        panic!("expected a product");
    };
    assert_eq!(p.display_label, "Amoxil (Amoxicillin 500 mg tablet)");
    // The database refuses it too, for any other writer.
    let moved = sqlx::query("UPDATE brands SET manufacturer_id = $1 WHERE id = $2")
        .bind(manufacturer.as_uuid())
        .bind(brand.as_uuid())
        .execute(&c.pool)
        .await;
    assert!(moved.is_err(), "brand moved away from its products");
}

#[sqlx::test(migrations = "../../migrations")]
async fn approval_refreshes_labels_from_final_parent_names(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let ingredient = c.ingredient("Amoxycillin").await;
    let formulation = c.formulation(&[(ingredient, "250")]).await;
    // The parent is renamed after the child's label was built.
    c.edit(
        c.maker,
        RecordRef::Ingredient(ingredient),
        1,
        CatalogueInput::Ingredient(IngredientInput {
            name: "Amoxicillin".into(),
        }),
    )
    .await
    .unwrap();
    c.approve(RecordRef::Ingredient(ingredient)).await;
    c.approve(RecordRef::Formulation(formulation)).await;
    let manufacturer = c.manufacturer("Cosmos").await;
    c.approve(RecordRef::Manufacturer(manufacturer)).await;
    let product = product_id(&c.medicine(formulation, manufacturer, None).await.unwrap());
    c.approve(RecordRef::Product(product)).await;

    let sku = c
        .create(
            c.maker,
            CatalogueInput::Sku(SkuInput {
                product_id: product,
                base_unit: "bottle".into(),
                presentation: "bottle".into(),
                contents: Some(ContentsInput {
                    amount: "100".into(),
                    unit: "ml".into(),
                }),
            }),
        )
        .await
        .unwrap();
    let CatalogueRecord::Sku(s) = &sku else {
        panic!("expected a SKU");
    };
    assert_eq!(s.display_label, "Amoxicillin 250 mg tablet, 100 mL bottle");
    assert!(s.stock_code.to_string().starts_with("SKU-"));
    c.approve(RecordRef::Sku(s.id)).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn lists_filter_by_text_from_the_start_of_a_word(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    for name in ["Amoxicillin", "Co-Amoxiclav", "Hydroxyamoxine", "Ibuprofen"] {
        c.ingredient(name).await;
    }
    let names = |page: &medina_application::context::Paged<CatalogueRecord>| {
        page.items
            .iter()
            .map(|r| match r {
                CatalogueRecord::Ingredient(i) => i.name.as_str().to_owned(),
                other => panic!("not an ingredient: {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    let list = |org, text: &'static str, page: Page| {
        let store = &c.store;
        async move {
            store
                .list(
                    org,
                    CatalogueEntity::Ingredient,
                    CatalogueStatus::ALL,
                    None,
                    Some(text),
                    page,
                )
                .await
                .unwrap()
        }
    };
    let all = Page::new(None, None).unwrap();

    // A word start anywhere in the name; never the middle of a word.
    assert_eq!(
        names(&list(c.org, "amox", all).await),
        ["Amoxicillin", "Co-Amoxiclav"]
    );
    assert!(names(&list(c.org, "moxi", all).await).is_empty());
    // Case and punctuation are ignored on both sides.
    assert_eq!(names(&list(c.org, "CO amox!", all).await), ["Co-Amoxiclav"]);
    assert_eq!(
        names(&list(c.org, "co-amoxiclav", all).await),
        ["Co-Amoxiclav"]
    );
    // Paging still works under the filter.
    let first = list(c.org, "amox", Page::new(Some(1), None).unwrap()).await;
    assert_eq!(names(&first), ["Amoxicillin"]);
    let rest = list(
        c.org,
        "amox",
        Page::new(Some(1), first.next_cursor).unwrap(),
    )
    .await;
    assert_eq!(names(&rest), ["Co-Amoxiclav"]);
    assert_eq!(rest.next_cursor, None);
    // Another organization's records never match.
    assert!(names(&list(c.other_org, "amox", all).await).is_empty());

    // The filter is valid SQL for every record type.
    for entity in [
        CatalogueEntity::Ingredient,
        CatalogueEntity::Manufacturer,
        CatalogueEntity::Brand,
        CatalogueEntity::Formulation,
        CatalogueEntity::Product,
        CatalogueEntity::Sku,
        CatalogueEntity::SkuUom,
        CatalogueEntity::Barcode,
        CatalogueEntity::Alias,
    ] {
        c.store
            .list(c.org, entity, CatalogueStatus::ALL, None, Some("x 1"), all)
            .await
            .unwrap_or_else(|e| panic!("{entity}: {e:?}"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn reads_stay_inside_the_organization_and_page_by_id(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let mut ids = Vec::new();
    for name in ["Ibuprofen", "Diclofenac", "Naproxen"] {
        ids.push(c.ingredient(name).await);
    }
    c.approve(RecordRef::Ingredient(ids[1])).await;

    let first = c
        .store
        .list(
            c.org,
            CatalogueEntity::Ingredient,
            CatalogueStatus::ALL,
            None,
            None,
            Page::new(Some(2), None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.items.len(), 2);
    let rest = c
        .store
        .list(
            c.org,
            CatalogueEntity::Ingredient,
            CatalogueStatus::ALL,
            None,
            None,
            Page::new(Some(2), first.next_cursor).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rest.items.len(), 1);
    assert_eq!(rest.next_cursor, None);

    let approved = c
        .store
        .list(
            c.org,
            CatalogueEntity::Ingredient,
            &[CatalogueStatus::Approved],
            None,
            None,
            Page::new(None, None).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(approved.items.len(), 1);

    let target = RecordRef::Ingredient(ids[0]);
    assert!(c.store.get(c.org, target).await.unwrap().is_some());
    assert!(c.store.get(c.other_org, target).await.unwrap().is_none());
    let mut foreign = c.meta(c.maker, None);
    foreign.organization_id = c.other_org;
    let draft = CatalogueInput::Ingredient(IngredientInput {
        name: "Ibuprofen".into(),
    })
    .validate()
    .unwrap();
    assert_eq!(
        code_of(c.store.update_draft(&foreign, target, 1, &draft).await),
        "NOT_FOUND"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn catalogue_changes_need_a_person(pool: PgPool) {
    let c = Catalogue::new(pool).await;
    let mut meta = c.meta(c.maker, None);
    meta.actor = medina_e2e::operator();
    let draft = CatalogueInput::Ingredient(IngredientInput {
        name: "Zinc".into(),
    })
    .validate()
    .unwrap();
    assert!(matches!(
        c.store.create_draft(&meta, &draft).await,
        Err(AppError::Forbidden(_))
    ));
}

/// Two writers creating the same identity at once must not both miss each other: under READ
/// COMMITTED neither sees the other's uncommitted row. Writers serialize on a transaction
/// lock per identity key, so the later one sees the earlier and flags it.
#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_twins_are_still_flagged(pool: PgPool) {
    let c = Catalogue::new(pool.clone()).await;
    let (formulation, manufacturer) = c.approved_parents().await;
    let first = product_id(&c.medicine(formulation, manufacturer, None).await.unwrap());
    let key: String = sqlx::query_scalar("SELECT identity_key FROM products WHERE id = $1")
        .bind(first.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();

    // Writer 1: a twin, uncommitted, written under the identity lock as the store does.
    let mut twin_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("catalogue-identity:{}:product:{key}", c.org))
        .execute(&mut *twin_tx)
        .await
        .unwrap();
    let twin = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO products (id, organization_id, product_kind, formulation_id,
                               manufacturer_id, display_label, identity_key,
                               created_by, updated_by)
         VALUES ($1, $2, 'medicine', $3, $4, 'Twin', $5, $6, $6)",
    )
    .bind(twin)
    .bind(c.org.as_uuid())
    .bind(formulation.as_uuid())
    .bind(manufacturer.as_uuid())
    .bind(&key)
    .bind(c.maker.as_uuid())
    .execute(&mut *twin_tx)
    .await
    .unwrap();

    // Writer 2: the store, while writer 1 is still open.
    let third = {
        let store = c.store.clone();
        let meta = c.meta(c.maker, Some("third-twin"));
        let draft = CatalogueInput::Product(medicine(formulation, manufacturer, None))
            .validate()
            .unwrap();
        tokio::spawn(async move { store.create_draft(&meta, &draft).await })
    };
    let mut waited = false;
    for _ in 0..200 {
        let blocked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'
               AND wait_event = 'advisory'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        if blocked > 0 || third.is_finished() {
            waited = blocked > 0;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    twin_tx.commit().await.unwrap();
    let third = product_id(&third.await.unwrap().unwrap());

    let candidates: Vec<Uuid> = c
        .store
        .list_duplicate_flags(c.org, RecordRef::Product(third))
        .await
        .unwrap()
        .into_iter()
        .filter(|f| f.entity_id == third.as_uuid())
        .map(|f| f.candidate_id)
        .collect();
    assert!(candidates.contains(&first.as_uuid()));
    assert!(
        candidates.contains(&twin),
        "missed the twin committed while it was writing"
    );
    assert!(waited, "the store did not wait for the identity lock");
}
