# ourtab data model

Schema for friends, groups, expenses, settlements, balances, categories, and
uploaded images.

Conventions that apply to every table:

- Primary keys are UUID v7 (time-ordered, so `ORDER BY id` is creation order and keyset pagination is cheap).
- Money is `bigint` in minor units (cents). Never floats, never decimals.
- One currency per group, stored as an ISO 4217 code on the group.
- Timestamps are `timestamptz`. Dates a person picks (when an expense happened) are `date`.
- Rows that carry history are soft-deleted with `deleted_at`, never removed.

## Diagram

```mermaid
erDiagram
    users {
        uuid id PK
        varchar email UK
        varchar display_name
        varchar password_hash
        uuid avatar_upload_id FK "optional"
        timestamptz created_at
        timestamptz updated_at
    }
    sessions {
        uuid id PK
        uuid user_id FK
        varchar token_hash UK
        timestamptz created_at
        timestamptz expires_at
    }
    friendships {
        uuid id PK
        uuid user_a_id FK "a < b"
        uuid user_b_id FK
        uuid requested_by_id FK
        enum status "pending | accepted"
        timestamptz created_at
        timestamptz accepted_at "null until accepted"
    }
    groups {
        uuid id PK
        varchar name
        char currency "ISO 4217"
        varchar emoji "one grapheme"
        uuid banner_upload_id FK "optional"
        uuid created_by_id FK
        timestamptz created_at
        timestamptz updated_at
        timestamptz archived_at "null = active"
    }
    group_members {
        uuid group_id PK,FK
        uuid user_id PK,FK
        enum role "owner | member"
        timestamptz joined_at
        timestamptz left_at "null = current member"
    }
    expenses {
        uuid id PK
        uuid group_id FK
        varchar description
        bigint amount_minor "> 0"
        uuid paid_by_id FK
        date spent_on
        enum split_method "equal | exact | percent | shares"
        text notes
        uuid created_by_id FK
        timestamptz created_at
        timestamptz updated_at
        timestamptz deleted_at
    }
    expense_splits {
        uuid expense_id PK,FK
        uuid user_id PK,FK
        bigint amount_minor "share owed, sums to expense"
        numeric weight "percent or shares as entered"
    }
    payments {
        uuid id PK
        uuid group_id FK
        uuid from_user_id FK
        uuid to_user_id FK
        bigint amount_minor "> 0"
        date paid_on
        text notes
        uuid created_by_id FK
        timestamptz created_at
        timestamptz updated_at
        timestamptz deleted_at
    }
    group_balances {
        uuid group_id PK,FK
        uuid user_a_id PK,FK "a < b"
        uuid user_b_id PK,FK
        bigint amount_minor "positive: a owes b"
        timestamptz updated_at
    }
    group_activity {
        uuid id PK
        uuid group_id FK
        uuid actor_id FK
        enum kind
        uuid subject_id "expense, payment or user"
        jsonb data "snapshot"
        timestamptz created_at
    }
    categories {
        uuid id PK
        uuid group_id FK
        varchar name "unique per group, case-insensitive"
        timestamptz created_at
    }
    expense_categories {
        uuid expense_id PK,FK
        uuid category_id PK,FK
    }
    uploads {
        uuid id PK
        uuid uploaded_by_id FK
        enum kind "avatar | group_banner"
        varchar storage_key UK "path under UPLOADS_DIR"
        varchar mime_type
        bigint size_bytes
        char sha256
        int width
        int height
        timestamptz created_at
    }

    users ||--o{ sessions : "signs in with"
    users ||--o{ friendships : "user_a"
    users ||--o{ friendships : "user_b"
    users ||--o{ group_members : "belongs to"
    groups ||--|{ group_members : "has"
    groups ||--o{ expenses : "records"
    users ||--o{ expenses : "paid by"
    expenses ||--|{ expense_splits : "split among"
    users ||--o{ expense_splits : "owes share"
    groups ||--o{ payments : "settled in"
    users ||--o{ payments : "from"
    users ||--o{ payments : "to"
    groups ||--o{ group_balances : "caches"
    groups ||--o{ group_activity : "logs"
    users ||--o{ group_activity : "acted"
    groups ||--o{ categories : "defines"
    expenses ||--o{ expense_categories : "tagged"
    categories ||--o{ expense_categories : "applied to"
    users ||--o{ uploads : "uploaded"
    uploads |o--o| users : "avatar"
    uploads |o--o| groups : "banner"
```

## Tables

### friendships

One row per pair. `user_a_id < user_b_id` is enforced with a check constraint so a pair can only exist once; `requested_by_id` records direction.

| Column          | Type        | Notes                                            |
| --------------- | ----------- | ------------------------------------------------ |
| id              | uuid        |                                                  |
| user_a_id       | uuid        | FK users. Check: `user_a_id < user_b_id`         |
| user_b_id       | uuid        | FK users                                         |
| requested_by_id | uuid        | FK users. Must equal a or b                      |
| status          | enum        | `pending`, `accepted`. Declining deletes the row |
| created_at      | timestamptz |                                                  |
| accepted_at     | timestamptz | Null until accepted                              |

Indexes: unique `(user_a_id, user_b_id)`; `(user_b_id)` so "my friends" is cheap from either side.

### groups

| Column           | Type         | Notes                                                                     |
| ---------------- | ------------ | ------------------------------------------------------------------------- |
| id               | uuid         |                                                                           |
| name             | varchar(100) |                                                                           |
| currency         | char(3)      | ISO 4217. Every expense and payment in the group uses it                  |
| emoji            | varchar(32)  | Exactly one emoji. Validated as a single grapheme cluster; defaults to 🧾 |
| banner_upload_id | uuid         | FK uploads, nullable, `ON DELETE SET NULL`                                |
| created_by_id    | uuid         | FK users                                                                  |
| created_at       | timestamptz  |                                                                           |
| updated_at       | timestamptz  |                                                                           |
| archived_at      | timestamptz  | Null while active. Archived groups are read-only                          |

### group_members

Membership history is kept: leaving sets `left_at` rather than deleting, because expenses still reference the person. Leaving requires a zero balance.

| Column    | Type        | Notes                    |
| --------- | ----------- | ------------------------ |
| group_id  | uuid        | PK part, FK groups       |
| user_id   | uuid        | PK part, FK users        |
| role      | enum        | `owner`, `member`        |
| joined_at | timestamptz |                          |
| left_at   | timestamptz | Null for current members |

Indexes: `(user_id)` for "my groups".

### expenses

One payer per expense. The split method and per-person shares live in `expense_splits`. Editing an expense updates the row in place; the previous state is captured in `group_activity`.

| Column        | Type         | Notes                                              |
| ------------- | ------------ | -------------------------------------------------- |
| id            | uuid         |                                                    |
| group_id      | uuid         | FK groups                                          |
| description   | varchar(200) |                                                    |
| amount_minor  | bigint       | Check `> 0`                                        |
| paid_by_id    | uuid         | FK users                                           |
| spent_on      | date         | The date the person picks, not when it was entered |
| split_method  | enum         | `equal`, `exact`, `percent`, `shares`              |
| notes         | text         | Nullable                                           |
| created_by_id | uuid         | FK users                                           |
| created_at    | timestamptz  |                                                    |
| updated_at    | timestamptz  |                                                    |
| deleted_at    | timestamptz  | Soft delete                                        |

Indexes: `(group_id, spent_on DESC, id DESC)` drives the expense list with keyset pagination (`WHERE (spent_on, id) < (?, ?)`), which stays fast at any history length.

### expense_splits

| Column       | Type          | Notes                                                                                                                |
| ------------ | ------------- | -------------------------------------------------------------------------------------------------------------------- |
| expense_id   | uuid          | PK part, FK expenses, cascade delete                                                                                 |
| user_id      | uuid          | PK part, FK users                                                                                                    |
| amount_minor | bigint        | Share owed. Check `>= 0`. Sum over the expense equals `amount_minor`                                                 |
| weight       | numeric(12,4) | The percent or share count as entered, so the form can be reopened as the user left it. Null for `equal` and `exact` |

The application computes shares and distributes leftover cents deterministically (largest remainder, ties broken by user id) so the sum always matches. Indexes: `(user_id)`.

### payments

A settlement: one person paying another inside a group. Reduces what `from` owes `to`.

| Column        | Type        | Notes                                        |
| ------------- | ----------- | -------------------------------------------- |
| id            | uuid        |                                              |
| group_id      | uuid        | FK groups                                    |
| from_user_id  | uuid        | FK users. Check `from_user_id <> to_user_id` |
| to_user_id    | uuid        | FK users                                     |
| amount_minor  | bigint      | Check `> 0`                                  |
| paid_on       | date        |                                              |
| notes         | text        | Nullable                                     |
| created_by_id | uuid        | FK users                                     |
| created_at    | timestamptz |                                              |
| updated_at    | timestamptz |                                              |
| deleted_at    | timestamptz | Soft delete                                  |

Indexes: `(group_id, paid_on DESC, id DESC)`.

### group_balances

The materialized answer to "who owes whom". One row per pair that has ever transacted, signed: positive means `a` owes `b`. A person's net position in a group is the sum of their rows. Simplified settlement suggestions (fewest transfers) are computed on the fly from the net positions and never stored.

| Column       | Type        | Notes                                            |
| ------------ | ----------- | ------------------------------------------------ |
| group_id     | uuid        | PK part, FK groups                               |
| user_a_id    | uuid        | PK part, FK users. Check `user_a_id < user_b_id` |
| user_b_id    | uuid        | PK part, FK users                                |
| amount_minor | bigint      | Positive: a owes b. Negative: b owes a           |
| updated_at   | timestamptz |                                                  |

Every write to `expenses`, `expense_splits`, or `payments` applies its delta to this table in the same transaction with `INSERT ... ON CONFLICT DO UPDATE SET amount_minor = amount_minor + delta`. Postgres row locks serialize concurrent updates to the same pair. A `rebuild_group_balances(group_id)` routine recomputes the table from the ledger and is the safety net if the two ever disagree.

### group_activity

Append-only feed and audit trail. `data` holds a JSON snapshot (for edits: before and after), so history survives even though expense rows are mutable.

| Column     | Type        | Notes                                                                                                                                                            |
| ---------- | ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| id         | uuid        |                                                                                                                                                                  |
| group_id   | uuid        | FK groups                                                                                                                                                        |
| actor_id   | uuid        | FK users                                                                                                                                                         |
| kind       | enum        | `group_created`, `member_added`, `member_left`, `expense_created`, `expense_updated`, `expense_deleted`, `payment_created`, `payment_updated`, `payment_deleted` |
| subject_id | uuid        | The expense, payment, or user concerned. Not a FK: subjects may be soft-deleted                                                                                  |
| data       | jsonb       | Snapshot                                                                                                                                                         |
| created_at | timestamptz |                                                                                                                                                                  |

Indexes: `(group_id, created_at DESC, id DESC)`.

### categories

Expense tags, owned by a group. Two groups can each have "Food"; one group
cannot have "Food" twice, in any casing. Deleting a category removes it from
the expenses it was applied to (junction rows cascade); the expenses themselves
are untouched.

| Column     | Type        | Notes                     |
| ---------- | ----------- | ------------------------- |
| id         | uuid        |                           |
| group_id   | uuid        | FK groups, cascade delete |
| name       | varchar(50) |                           |
| created_at | timestamptz |                           |

Indexes: unique `(group_id, lower(name))`, an expression index created with raw SQL.

### expense_categories

Many-to-many. An expense may have zero or many categories. The application checks that the category belongs to the expense's group.

| Column      | Type | Notes                                  |
| ----------- | ---- | -------------------------------------- |
| expense_id  | uuid | PK part, FK expenses, cascade delete   |
| category_id | uuid | PK part, FK categories, cascade delete |

Indexes: `(category_id)` for "expenses tagged X".

### uploads

One row per uploaded image. The bytes are stored outside the database, under
a configurable `UPLOADS_DIR` (a Docker volume in compose), at `storage_key`.
Other tables reference the row: `users.avatar_upload_id` and
`groups.banner_upload_id`, both nullable with `ON DELETE SET NULL` so removing
an upload simply clears the picture. Moving to object storage later only
changes what `storage_key` means.

| Column         | Type         | Notes                                                                 |
| -------------- | ------------ | --------------------------------------------------------------------- |
| id             | uuid         |                                                                       |
| uploaded_by_id | uuid         | FK users                                                              |
| kind           | enum         | `avatar`, `group_banner`. Decides size limits and processing          |
| storage_key    | varchar(255) | Unique. Path relative to the uploads root, e.g. `avatars/<uuid>.webp` |
| mime_type      | varchar(100) |                                                                       |
| size_bytes     | bigint       | Check `> 0`                                                           |
| sha256         | char(64)     | Hex digest, for integrity checks and dedupe                           |
| width, height  | integer      | Nullable                                                              |
| created_at     | timestamptz  |                                                                       |

## Why it stays fast on old groups

- The group page reads `group_balances` (at most one row per pair of members), never the ledger.
- The expense list is a single index range scan with keyset pagination. Page 400 costs the same as page 1.
- Balances are updated incrementally on write, so nothing ever scans the whole history on the request path.
- The activity feed has its own index and is paginated the same way.

## Decisions to confirm

1. **One currency per group.** Simplest correct model. Multi-currency would need balances per currency and exchange rates on each expense. Recommend deferring.
2. **Single payer per expense.** Covers the common case. Multiple payers later would add an `expense_payers` table without touching anything else.
3. **Edits mutate in place, history lives in `group_activity`.** The alternative, versioned expense rows, keeps every query filtering on "current version". Snapshots in the feed are cheaper and give the same audit trail.
4. **Friends gate discovery, not membership.** You add group members from your friends list. Any member can add their friends. Invite links or email invites can come later as a separate table.
5. **Leaving a group requires a zero balance**, and the membership row stays with `left_at` set.
6. **Soft delete for expenses and payments**, hard delete for declined friend requests.
7. **No categories or receipts yet.** A nullable `category` column or a `categories` table can be added later without migration pain. Receipt images would be a separate `attachments` table.
8. **Pairwise balances rather than only net per member.** Slightly more rows, but shows "you owe Bob 12.50" directly and still gives net positions by summing.
9. **Images on disk, metadata in the database.** A single `uploads` table with a `storage_key` keeps the database small and makes object storage a drop-in later. Uploads are processed on the way in (resized, re-encoded) so `kind` decides the limits.
10. **Emoji stored as text, validated in the app.** One grapheme cluster, up to 32 characters to allow ZWJ sequences and skin tones.
11. **Categories are hard-deleted.** They carry no money. Removing one untags its expenses via cascade. Renaming is an update.
12. **Same-group check for categories is application-enforced.** A database trigger could enforce that an expense and its categories share a group, but the service layer is the only writer and already loads both.
