# Architektura — ZSL Order

Dokument opisuje budowę aplikacji, podział odpowiedzialności, kolejność
warstw HTTP, przepływy danych i decyzje projektowe. Szczegóły kontraktu
API znajdują się w [API.md](API.md), a mechanizmy ochrony w
[SECURITY.md](SECURITY.md).

## 1. Cele projektowe

1. **Minimalizacja danych** — brak pól osobowych; uczeń to losowy login
   i pseudonimowy kod.
2. **Prostota operacyjna** — jedna binarka, jedna baza SQLite, brak
   zewnętrznych usług i CDN.
3. **Bezpieczeństwo domyślne** — restrykcyjne ciasteczka, CSRF, RBAC,
   CSP, Argon2id, rate limiting.
4. **Szybkość** — asynchroniczny Rust, lokalna baza, brak narzutu
   frameworka frontendowego.
5. **Czytelność** — małe moduły, jawne trasy i guardy ról.

## 2. Widok ogólny

```text
┌──────────────────────────────────────────────────────────────┐
│ Przeglądarka (HTML/CSS/JS, bez build-stepu)                  │
│  login · student · kitchen · admin · common.js               │
└───────────────────────────┬──────────────────────────────────┘
                            │ HTTP(S), ciasteczko sesji
┌───────────────────────────▼──────────────────────────────────┐
│ Axum Router (src/main.rs)                                    │
│  client_ip → headers → origin_guard → routes                 │
│                                                              │
│  publiczne:  /api/auth/login, /api/public/info, /api/healthz │
│  chronione:  auth_middleware (sesja + CSRF + forced change)  │
│              ├─ /api/auth/*                                  │
│              ├─ /api/student/*  + require_student            │
│              ├─ /api/staff/*    + require_staff              │
│              └─ /api/admin/*    + require_admin              │
└───────────────────────────┬──────────────────────────────────┘
                            │ sqlx
┌───────────────────────────▼──────────────────────────────────┐
│ SQLite (baza.db, WAL)                                        │
│  users · sessions · menu_items · orders · order_items        │
│  settings · audit_log                                        │
└──────────────────────────────────────────────────────────────┘
```

Aplikacja jest monolitem: serwer HTTP, logika biznesowa, dostęp do bazy
i serwowanie statycznych plików znajdują się w jednym procesie. To
świadoma decyzja — dla jednej stołówki prostsza i bezpieczniejsza niż
rozdzielanie usług.

## 3. Moduły

| Plik | Odpowiedzialność |
| --- | --- |
| `src/main.rs` | konfiguracja routera, trasy, nagłówki bezpieczeństwa, `origin_guard`, serwowanie `frontend/`, start serwera |
| `src/config.rs` | wczytywanie `.env` i `config.json`, walidacja trybu wdrożenia, `PUBLIC_URL`, zaufanych proxy, `CLIENT_IP_HEADER` i `sqlite_url()` |
| `src/client_ip.rs` | ustalanie adresu klienta: gniazdo TCP w `local`, `CF-Connecting-IP` od zaufanego proxy w `tunnel`, `X-Forwarded-For`/`X-Real-IP` tylko od `TRUSTED_PROXIES` |
| `src/guard.rs` | walidacja `Host` i `Origin` dla obu trybów wdrożenia |
| `src/state.rs` | `AppState`: pula DB, konfiguracja, dummy hash, limiter logowania, ziarno klucza ML-DSA-65 |
| `src/db.rs` | schemat, indeksy, seed ustawień i menu, czyszczenie, bootstrap admina, audyt, ustawienia |
| `src/auth.rs` | sesje cookie i Bearer, token API (ML-DSA-65) (claims, podpis, weryfikacja), CSRF, guardy ról, limiter logowania |
| `src/security.rs` | Argon2id, generatory loginów/haseł/kodów, SHA-256 tokenów, sekret `pq.key`, porównanie w czasie stałym |
| `src/password_policy.rs` | jedno źródło polityki haseł: minima dla ucznia (10) i personelu (12), limit 128, komunikat wymagań |
| `src/logging.rs` | inicjalizacja `tracing` (JSON na stdout, journald), middleware logujące żądania; adres klienta tylko po `LOG_CLIENT_IP=1` |
| `src/netinfo.rs` | adres dostępowy w sieci lokalnej wyliczany z adresu nasłuchu (log startowy) |
| `src/util.rs` | czas UTC, doba i godziny w `Europe/Warsaw`, formatowanie dat, walidacja `HH:MM` |
| `src/error.rs` | `AppError`, spójne odpowiedzi JSON, mapowanie błędów SQL/Argon2/IO, logowanie błędów wewnętrznych |
| `src/handlers/auth.rs` | login, wydanie tokenu API, logout, `me`, zmiana hasła, logowanie zdarzeń bezpieczeństwa |
| `src/handlers/public.rs` | publiczne informacje o stołówce i `/api/healthz` |
| `src/handlers/menu.rs` | menu ucznia i personelu, CRUD pozycji, szybka korekta stanu (`/menu/:id/stock`) |
| `src/handlers/orders.rs` | składanie/anulowanie zamówień z rezerwacją stanu, limity przerw, QR, kolejka kuchni, pickup, zmiana statusów, raport |
| `src/handlers/breaks.rs` | API przerw: CRUD dla admina, lista aktywnych dla personelu |
| `src/breaks.rs` | walidacja przerw, okna czasowe, dzień odbioru z fallbackiem na `created_at` |
| `src/stock.rs` | dzienny stan magazynowy: leniwy reset dobowy, warunkowa rezerwacja w transakcji, zwrot przy anulowaniu |
| `src/handlers/admin.rs` | statystyki, aktywność, konta, generowanie, reset haseł, usuwanie kont, eksport CSV, ustawienia, audyt |

## 4. Cykl żądania HTTP

Kolejność warstw (od zewnątrz):

0. **`client_ip`** — ustala adres klienta: w `local` z gniazda TCP,
   w `tunnel` z `CF-Connecting-IP` tylko od zaufanego proxy; gdy
   ustawiono `CLIENT_IP_HEADER`, czyta `X-Forwarded-For`/`X-Real-IP`
   wyłącznie od `TRUSTED_PROXIES`. Wynik trafia do rozszerzeń żądania
   jako `ClientIp`.
1. **`request_log`** — mierzy czas i loguje metodę, ścieżkę bez query,
   status i czas odpowiedzi. Nie loguje nagłówków, ciasteczek, tokenów
   CSRF, ciał żądań ani adresów IP. Dla `/api/*` poziom zależy od statusu
   (info / warn / error), dla statyków sukces jest na poziomie `debug`.
2. **`security_headers`** — dodaje CSP, `X-Content-Type-Options`,
   `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`,
   COOP/CORP; HSTS tylko w `tunnel`; dla `/api/*` dodaje
   `Cache-Control: no-store`.
3. **`origin_guard`** — waliduje `Host` (w `tunnel` musi wskazywać
   `PUBLIC_URL` albo loopback), a dla metod innych niż
   `GET`/`HEAD`/`OPTIONS` blokuje `Sec-Fetch-Site: cross-site` oraz
   niezgodny `Origin`.
4. **`RequestBodyLimitLayer`** — limit 64 KiB.
5. **Router** — dopasowanie ścieżki i metody; statyczne pliki z
   `frontend/` przez `ServeDir`, `/` przekierowuje na `/login`.
6. **`auth_middleware`** (tylko trasy chronione) — dwa warianty:
   - **ciasteczko `zsl_session`**:
     - odczyt ciasteczka i walidacja formatu (64 hex),
     - SHA-256 tokenu i odczyt sesji + użytkownika z bazy,
     - sprawdzenie wygaśnięcia i `active`,
     - weryfikacja CSRF dla metod zmieniających stan,
     - odświeżenie `last_seen_at` maks. raz na 5 minut,
   - **`Authorization: Bearer <token API (ML-DSA-65)>`**:
     - weryfikacja ML-DSA-65 (FIPS 204), `iss`, `aud`, `exp` i rozmiaru tokenu,
     - `jti` → `token_hash = SHA3-256("jwt:" + jti)` → wiersz `sessions`,
     - zgodność `sub`/`login`/`role`/`code` z aktualnym kontem,
     - sprawdzenie `active` i wygaśnięcia; brak CSRF (przeglądarka nie
       dołącza nagłówka automatycznie),
   - wspólna blokada kont z `must_change_password`,
   - wstawienie `AuthUser` do rozszerzeń żądania.
7. **Guard roli** (`require_student`, `require_staff`, `require_admin`) —
   porównanie `AuthUser.role`.
8. **Handler** — walidacja, logika, SQL, audyt, odpowiedź JSON.

Dzięki `auth_middleware` handlery nie muszą same sprawdzać sesji ani CSRF.
Guardy ról są nakładane przez `route_layer` na poddrzewa tras, więc nowy
endpoint w `/api/admin` automatycznie dziedziczy wymóg roli `admin`.

## 5. Przepływy

### 5.1. Logowanie (sesja ciasteczkowa)

```text
POST /api/auth/login
  → limiter.check(ip, login)
  → SELECT user BY login
      ├─ brak użytkownika → verify(dummy_hash) → 401 (wyrównanie czasu)
      └─ jest → verify(Argon2id)
  → nieaktywne / błędne hasło → 401
  → wygeneruj token sesji (32 B) + CSRF (32 B)
  → zapisz SHA-256(token) w sessions
  → Set-Cookie + JSON {user, csrf_token}
```

### 5.2. Token API (token API (ML-DSA-65))

```text
POST /api/auth/token
  → ta sama weryfikacja hasła i limiter co login
  → wygeneruj jti (16 B) + claims (sub, login, role, code, iss, aud, iat, exp)
  → podpisz ML-DSA-65 (FIPS 204) sekretem z pq.key
  → zapisz SHA3-256("jwt:" + jti) w sessions (csrf_token = '', TTL 15 min)
  → audyt token_issued + JSON {access_token, token_type, expires_in, user}

Żądanie chronione:
Authorization: Bearer <token API (ML-DSA-65)>
  → auth_middleware: weryfikacja podpisu/iss/aud/exp
  → odczyt sesji po SHA3-256("jwt:" + jti)
  → zgodność claims z aktualnym kontem + active
  → bez CSRF (nagłówek nie jest wysyłany automatycznie)
```

Dzięki wpisowi w `sessions` token API można unieważnić natychmiast —
tak samo jak sesję ciasteczkową. `pq.key` jest wczytywany przy starcie;
jego usunięcie i restart unieważnia wszystkie tokeny.

### 5.3. Złożenie zamówienia

```text
POST /api/student/orders
  → auth + CSRF + rola student
  → sprawdź ordering_enabled, limity otwartych zamówień
  → sprawdź klucz idempotencji (powtórka zwraca istniejące zamówienie)
  → waliduj płatność, dzień odbioru (0–order_days_ahead) i pozycje
  → BEGIN IMMEDIATE
      → sprawdź przerwę (wymagana, gdy są aktywne) i okno pickup_time
      → sprawdź limity per przerwa (dzień + przerwa + uczeń)
      → leniwy reset stanu na dziś (stock::reset_daily_stock)
      → rezerwacja stanu tylko dla zamówień na dziś (stock::reserve)
      → wygeneruj unikalny code (6 liter) i qr_token (24 B)
      → INSERT orders (pickup_date, break_id)
      → INSERT order_items (snapshot nazwy i ceny, stock_reserved)
    COMMIT
  → audit(order_created)
  → 201 OrderView
```

Klucz idempotencji jest sprawdzany **przed** rezerwacją stanu, więc
ponowienie żądania nie zdejmuje sztuk drugi raz. `BEGIN IMMEDIATE`
serializuje zapisy, a warunkowy `UPDATE ... WHERE stock_remaining >= ?`
gwarantuje, że dwie osoby nie kupią ostatniej sztuki — przegrany dostaje
`409` z nazwami wyczerpanych pozycji, a nie `500`. Po wyczerpaniu
`busy_timeout` baza zwraca `SQLITE_BUSY`, które `AppError` mapuje na
`503 unavailable` z `Retry-After: 1`.

Transakcja gwarantuje, że zamówienie nie powstanie bez pozycji. Kody są
losowane z ponawianiem przy kolizji (unikalne indeksy w bazie).

### 5.4. Stan magazynowy

- `src/stock.rs` trzyma logikę dziennego limitu: `reset_daily_stock`
  (leniwy reset z `stock_default` przy pierwszym odczycie nowego dnia),
  `reserve` (warunkowy `UPDATE` w transakcji zamówienia) i
  `return_order_stock` (zwrot tylko dla dzisiejszego zamówienia i tylko
  pozycji z `order_items.stock_reserved = 1`).
- Brak zadania w tle: reset wykonuje się przy odczycie menu, złożeniu
  zamówienia, zmianie stanu i raporcie. Doba jest liczona w
  `Europe/Warsaw`, także w dniach zmiany czasu.
- Anulowanie przez ucznia i administratora zwraca stan tylko wtedy, gdy
  dzień odbioru zamówienia to dziś (dla starych wierszy: dzień złożenia)
  i nie zostało wydane ani nieodebrane.
- Zamówienie na przyszły dzień nie rezerwuje stanu
  (`order_items.stock_reserved = 0`); stan przyszłych dni nie jest
  rezerwowany ani kontrolowany — to świadome ograniczenie pierwszej
  wersji.
- Stan jest widoczny w menu ucznia (`stock_remaining`), na kartach menu
  personelu i w raporcie dziennym. CSV raportu pieniężnego pozostaje bez
  zmian.

### 5.5. QR i odbiór

- QR generuje serwer w `GET /api/student/orders/:id/qr.svg` na podstawie
  `qr_token`; w obrazie jest wyłącznie nieprzejrzysty token, bez loginu,
  kodu ucznia, ID konta, ceny, URL i tokenu sesji.
- Kuchnia skanuje QR (`BarcodeDetector` + `getUserMedia`, z lokalnym
  jsQR gdy `BarcodeDetector` jest niedostępny) albo wpisuje
  kod lub używa czytnika USB działającego jak klawiatura (Enter =
  szukaj). `POST /api/staff/pickup` normalizuje krótki kod do wielkich
  liter, opcjonalnie usuwa starszy prefiks `ZSL:` i szuka po `qr_token`
  lub `code`.
- Pickup akceptuje tylko zamówienie, którego `pickup_date` to dziś,
  w statusie `ordered`; po `issued` kod jest jednorazowo zużyty. Pickup
  **nie zmienia** statusu — wydanie następuje przez
  `PATCH /api/staff/orders/:id`.
- Każde udane wyszukanie trafia do audytu; nieudane próby zasilają
  `PickupLimiter`.

### 5.6. Zmiana statusu i płatności

- Statusy: `ordered` (przyjęte), `issued` (wydane), `cancelled`
  (anulowane jawnie), `uncollected` (nieodebrane w terminie).
- Kuchnia: `ordered → issued`; `issued` automatycznie ustawia `paid`
  i zapisuje `issued_at`.
- Kuchnia nie może modyfikować zamówień `issued`/`cancelled`/
  `uncollected` ani zamówień, których dzień odbioru nie jest dzisiejszy.
- Student może anulować tylko własne nieopłacone `ordered`.
- Administrator może ustawić `ordered`/`issued`/`cancelled` i płatność;
  korekta nieodebranego zdejmuje `uncollected_at`.
- `mark_uncollected` zamyka zamówienie po **końcu przerwy +
  `pickup_limit_minutes`** (strefa szkoły), a nie po samym upływie czasu
  od `created_at`. Zamówienia z poprzednich dni zamyka zawsze; dzisiejsze
  bez przerwy (stare dane) pomija. `pickup_limit_minutes = 0` wyłącza
  auto-oznaczanie. Blokada `max_uncollected` liczy tylko zamówienia
  `uncollected` z `uncollected_at` ustawionym przez tę regułę.

### 5.7. Statystyki aktywności

`GET /api/admin/stats/activity?days=1..90`:

```text
→ wybierz zakres [początek doby Europe/Warsaw (dziś - days + 1), teraz]
→ jedno zapytanie o zamówienia z zakresu (created_at, status, payment_status, total)
→ agregacja w Rust:
    ├─ daily[] — liczba, wydane, anulowane, utarg (tylko paid, bez cancelled)
    ├─ hourly_today[] — 24 kubełki dla dzisiejszych zamówień
    ├─ status_counts / payment_counts
    └─ totals (orders, issued, cancelled, revenue, średnia)
→ drugie zapytanie: TOP 8 pozycji (JOIN order_items, bez anulowanych)
→ JSON gotowy do wykresów canvas
```

Dni są grupowane według **Europe/Warsaw** (niezależnie od strefy serwera),
a znaczniki czasu w bazie pozostają w UTC. Statystyki nie zawierają danych
osobowych.

### 5.8. Usuwanie i dezaktywacja kont (pojedynczo i masowo)

`DELETE /api/admin/users/:id`:

```text
→ odrzuć usunięcie własnego konta (400)
→ odczytaj login i rolę celu
→ jeśli admin: sprawdź, czy istnieje inny aktywny administrator (409)
→ BEGIN
    → policz zamówienia konta (kept_orders)
    → DELETE sessions użytkownika (plus kaskada FK)
    → DELETE users (0 wierszy → rollback)
    → orders.user_id → NULL (zapisany wcześniej przez FK ON DELETE SET NULL)
  COMMIT
→ audit(user_deleted) + tracing::warn
```

Konto znika (login, hash, sesje), ale **historia zamówień zostaje** —
w interfejsie zamówienie pokazuje się jako „konto usunięte". Schemat
(`0007`) ma `orders.user_id = NULL` z `ON DELETE SET NULL`.

Akcje masowe (krok 1 `bulk-preview`, krok 2 `bulk-delete` /
`bulk-deactivate`):

```text
→ krok 1: rozstrzygnij wybór (lista ID albo filtr) i zwróć
    rozstrzygnięte ids + konta chronione (własne konto, aktywni admini)
→ krok 2: BulkActionLimiter (5 błędnych haseł/konto/15 min → 429)
    → weryfikacja hasła admina (re-autoryzacja, 401 przy błędzie)
    → BEGIN IMMEDIATE
        → rozstrzygnij ten sam wybór; niezgodna liczba/zbiór → 409 + rollback
        → lista ID zawiera konto chronione → 409 + rollback
        → bulk_execute: DELETE/UPDATE users + DELETE sessions
          (dla delete: orders.user_id → NULL przez FK)
      COMMIT
    → audit(bulk_users_deleted | bulk_users_deactivated) + tracing::warn
```

Masowa dezaktywacja ustawia `active = 0` i usuwa sesje (konta zostają,
wymagają `must_change_password` przy ponownym logowaniu). Limity:
`500` kont na operację, `50` szczegółów w podglądzie, `50` ID w audycie.

### 5.9. Eksport CSV metadanych

`GET /api/admin/users/export.csv` używa tych samych filtrów co lista kont
(`role`, `active`, `q`), limit 20 000 wierszy:

```text
→ QueryBuilder z bindowanymi parametrami
→ nagłówek: login;rola;kod;aktywne;haslo_startowe;utworzono;ostatnie_logowanie
→ każda komórka w cudzysłowach, escapowanie ", ochrona przed formułami (= + - @)
→ BOM UTF-8 + CRLF (Excel)
→ Content-Disposition: attachment; filename="konta-zsl-order-RRRR-MM-DD.csv"
→ Cache-Control: no-store + audit(users_exported)
```

Kolumna `haslo_startowe` mówi tylko, czy konto nadal ma wymuszoną zmianę
hasła — **nie zawiera hasła**. System nie przechowuje haseł jawnych.

### 5.10. Logowanie techniczne

- `logging::init()` konfiguruje `tracing` do zapisu **JSON na stdout**.
  Aplikacja nie tworzy plików ani katalogu `logs/`; pod systemd stdout
  trafia do journald.
- Domyślny filtr: `info,sqlx=warn,hyper=warn,axum=warn`; można nadpisać
  przez `RUST_LOG`.
- Każdy wpis ma `timestamp`, `level` i `fields` (m.in. `event`, `method`,
  `path`, `status`, `latency_ms`).
- Zdarzenia: start/konfiguracja/baza/serwer, logowania (sukces,
  `login_failed`, `login_locked`), wydanie tokenu API, zmiany haseł,
  generowanie/aktualizacja/usuwanie kont, reset hasła, eksport CSV, błędy
  wewnętrzne i błędy zapisu audytu.
- **Nigdy** nie logujemy haseł, tokenów sesji/CSRF/token API (ML-DSA-65), sekretu `pq.key`,
  ciasteczek ani ciał żądań. Logowanie żądań nie zapisuje parametrów
  zapytania. Adres IP występuje wyłącznie w zdarzeniach bezpieczeństwa
  (`login_failed`, `login_locked`, `pickup_locked`), a zamiast loginu
  zapisywane jest `account_id`.

## 6. Model danych (skrót)

```text
users 1───* sessions
users 1───* orders 1───* order_items
menu_items 1───* order_items (opcjonalnie, ON DELETE SET NULL)
users 1───* audit_log (actor_id, opcjonalnie)
settings (key/value)
```

Pełny schemat: [DATABASE.md](DATABASE.md).

Kluczowe decyzje:

- **Snapshot pozycji** — `order_items.name` i `price_cents` są kopiowane
  w momencie zakupu. Edycja lub ukrycie menu nie zmienia historii.
- **Alergeny jako kody** — `menu_items.allergen_codes` (lista po
  przecinkach, 14 kodów UE, baza `migrations/0009_menu_allergen_codes.sql`);
  backend waliduje przez whitelistę (`ALLERGEN_CODES`,
  `normalize_allergens`) i odrzuca nieznane kody (`400`), API zwraca
  tablicę, a etykiety po polsku są w `common.js`. Stare pole tekstowe
  `allergens` usunięte przez `DROP COLUMN`.
- **Miękkie ukrywanie menu** — `available = 0` zamiast `DELETE`, aby nie
  tracić referencji.
- **Historia zamówień przeżywa konto** — `orders.user_id` ma
  `ON DELETE SET NULL`, a API pokazuje `konto usunięte`.
- **Przerwy bez kopiowania nazwy** — `orders.break_id` wskazuje
  `breaks.id` z `ON DELETE SET NULL`; przerwy z historią wyłącza się
  zamiast usuwać, więc raporty zachowują nazwę.
- **Tokeny tylko jako skróty** — sesje nie zawierają jawnego tokenu;
  `qr_token` jest jawny w bazie (potrzebny do generowania QR), ale baza
  powinna być chroniona jak każdy zbiór danych.

## 7. Frontend

- Czysty HTML/CSS/JS, bez frameworka, bez transpilacji, bez CDN.
- Wszystkie skrypty są zewnętrzne (`<script src>`), CSP nie dopuszcza
  kodu inline ani `eval`.
- `common.js`:
  - wrapper `fetch` z `credentials: same-origin` i `cache: no-store`,
  - automatyczne dodawanie `X-CSRF-Token`,
  - obsługa `401` (przekierowanie na login),
  - dialog wymuszonej zmiany hasła,
  - `bootPage(expectedRole, callback)` — pobiera `/api/auth/me`,
    sprawdza rolę, blokuje renderowanie przy `must_change_password`,
  - funkcje DOM (`h`, `textContent`, bez `innerHTML`), formatowanie PLN,
    dat, statusów, toasty.
- `staff-common.js` — wspólne komponenty kuchni i admina: menedżer menu,
  karty zamówień (dzień odbioru i przerwa), raport z rozbiciem na przerwy,
  wynik wyszukiwania pickup.
- `charts.js` — lekkie wykresy na canvasie (linia, słupki, słupki poziome),
  świadome DPR, responsywne, kolory z CSS variables; bez zewnętrznych
  bibliotek i bez CDN.
- `student.js` — menu, koszyk, wybór dnia odbioru i przerwy, checkout,
  potwierdzenie z QR, lista zamówień.
- `kitchen.js` — kolejka, formularz pickup, skaner QR kamery
  (`BarcodeDetector`, a gdy go brak — lokalny `vendor/jsQR.js` ładowany
  dynamicznie tylko na stronie kuchni) z fallbackiem na pole tekstowe.
- `vendor/jsQR.js` — jsQR 1.4.0 (Apache-2.0) serwowany z własnego
  serwera; bez CDN, bez inline JS, bez zmian w CSP. Szczegóły i sumy
  SHA-256: `frontend/vendor/README.md`.
- `admin.js` — statystyki, wykresy aktywności (7/14/30/90 dni), konta,
  generowanie, eksport metadanych CSV (fetch + blob), jednorazowy CSV
  z hasłami startowymi budowany lokalnie (Blob, bez żądania do serwera),
  reset hasła, usuwanie konta z potwierdzeniem loginu, menu, zamówienia,
  ustawienia, audyt.
- Renderowanie opiera się na `textContent` i tworzeniu węzłów, co ogranicza
  ryzyko XSS; brak `innerHTML`, `eval`, `document.write`.

## 8. Baza danych i współbieżność

- SQLite w trybie **WAL** (`journal_mode=WAL`), `synchronous=NORMAL`,
  `busy_timeout=5s`, `foreign_keys=ON`.
- Pula połączeń `max_connections` (1–128, domyślnie 16); SQLite i tak
  serializuje zapisy, więc większa pula nie zwiększa przepustowości zapisu.
- Zapisy zamówienia w transakcji; odczyty równoległe.
- Indeksy pod kolejność zamówień, sesje, menu i audyt.
- Czasy w bazie: Unix UTC. `start_of_today()` liczy początek doby
  w `Europe/Warsaw` (statystyki dzienne), z poprawną obsługą DST.
- `pickup_time` to tekst `HH:MM` — godzina ścienna, bez strefy; wyświetlana
  bez konwersji.

## 9. Start aplikacji

```text
main()
  → logging::init() (JSON na stdout / journald)
  → Config::load_or_create("config.json" + .env)
      → walidacja DEPLOY_MODE, BIND_ADDR, TRUSTED_PROXIES, PUBLIC_URL
      → w tunnel: loopback + PUBLIC_URL wymagane, COOKIE_SECURE=true
  → db::init()
      → połączenie SQLite + PRAGMA
      → CREATE TABLE/INDEX IF NOT EXISTS
      → seed settings (INSERT OR IGNORE)
      → seed menu (tylko gdy tabela pusta)
      → cleanup (sesje wygasłe, audyt > 90 dni)
      → ensure_initial_admin (tylko gdy brak adminów)
  → dummy_hash (Argon2id)
  → load_or_create_jwt_secret("pq.key") (0600, 64+ hex)
  → build_router(state)
  → TcpListener::bind(BIND_ADDR)
      └─ przy błędzie: czytelny błąd i zakończenie, bez fallbacku
  → axum::serve(...)
```

Aplikacja nie zmienia już w locie interfejsu nasłuchu. W trybie `tunnel`
odmówi startu, jeśli `BIND_ADDR` nie jest adresem pętlowym, a w obu
trybach zakończy się błędem, gdy port jest zajęty.

## 10. Decyzje i kompromisy

| Decyzja | Uzasadnienie | Kompromis |
| --- | --- | --- |
| SQLite zamiast PostgreSQL | zero administracji, łatwy backup, wystarcza dla jednej stołówki | jeden zapisujący proces, brak replikacji |
| własne sesje w DB | pełna kontrola, natychmiastowe unieważnianie | dodatkowy odczyt DB na żądanie |
| token API (ML-DSA-65) tylko jako drugi kanał | wygoda klientów API bez rezygnacji z ciasteczek `HttpOnly` | dwa warianty w middleware, krótki TTL 15 min |
| sesja DB także dla token API (ML-DSA-65) | natychmiastowa rewokacja (logout/zmiana hasła/dezaktywacja) | wpis w `sessions` na każdy token |
| SHA-256 tokenów sesji | wyciek bazy nie ujawnia ciasteczek | brak możliwości odzyskania tokenu (nie jest potrzebny) |
| CSRF + origin guard | ochrona podwójna dla przeglądarki | klienci Bearer są zwolnieni z CSRF |
| brak rejestracji | zero danych osobowych, kontrola kont | ręczne generowanie kont |
| brak e-mail/SMS | brak danych kontaktowych | brak samoobsługowego resetu |
| płatność przy ladzie | brak danych kart | brak przedpłaty online |
| snapshoty pozycji | historia odporna na zmiany menu | większe zużycie miejsca (nieistotne) |
| frontend bez build-stepu | prostota, mniejsza powierzchnia ataku, łatwy audyt | brak typowania i gotowych komponentów |
| jeden plik binarny | łatwe wdrożenie | brak hot-reload w produkcji |

## 11. Skalowanie

Rozwiązanie jest projektowane na jedną placówkę:

- dziesiątki–setki uczniów, kilka tysięcy zamówień dziennie w szczytach,
- SQLite WAL obsłuży wiele odczytów i serializowane zapisy,
- lista zamówień jest ograniczona (300), więc UI pozostaje szybkie,
- indeksy pokrywają typowe zapytania (status + czas, użytkownik + czas).

Przy większej skali należy rozważyć PostgreSQL, kolejkę/worker do
raportów i osobną warstwę cache, ale to poza zakresem obecnej wersji.
Nie należy uruchamiać wielu instancji aplikacji na tym samym pliku SQLite
przez NFS — SQLite nie jest do tego przeznaczony.

## 12. Testowalność

- Testy jednostkowe w modułach `config`, `security`, `auth`, `util`,
  `stock`, `handlers::admin` (`cargo test`), w tym roundtrip token API (ML-DSA-65),
  odrzucenie złego sekretu/wygaśnięcia, escapowanie CSV i ochrona przed
  formułami, 20 równoległych rezerwacji ostatniej sztuki, reset stanu w
  dniach zmiany czasu i zwrot tylko z dzisiejszego zamówienia.
- Logika handlerów jest cienka; większość walidacji jest jawna i łatwa do
  pokrycia testami integracyjnymi.
- Aplikacja nie wymaga frontendu do testów API — wystarczy `curl`.
- Dla testów E2E należy użyć osobnego katalogu roboczego (własny
  `config.json`, `baza.db`, port), aby nie dotknąć danych produkcyjnych.
