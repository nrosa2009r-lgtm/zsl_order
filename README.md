# ZSL Order

System zamawiania posiłków dla stołówki szkolnej ZSŁ. Trzy niezależne panele
(uczeń, kuchnia, administrator), kody QR do odbioru zamówień i projekt
nastawiony na minimalizację danych: **system nie przechowuje imion, nazwisk,
adresów e-mail, numerów telefonów ani innych danych osobowych uczniów**.

Uczniowie otrzymują wyłącznie losowe loginy i hasła. W systemie występują pod
pseudonimowym kodem (`display_code`). Płatność odbywa się przy ladzie
(gotówka lub karta), więc aplikacja nie dotyka danych kart płatniczych.

**Wersja 1.0.0** · **Autor:** natan-rosa ·
[historia zmian](CHANGELOG.md) · [procedura wydania](docs/RELEASE.md)

> Dokumentacja techniczna: [API](docs/API.md) ·
> [architektura](docs/ARCHITECTURE.md) ·
> [bezpieczeństwo](docs/SECURITY.md) ·
> [wdrożenie](docs/DEPLOYMENT.md) ·
> [baza danych](docs/DATABASE.md) ·
> [prywatność i RODO](docs/PRIVACY.md) ·
> [checklista wdrożenia](docs/CHECKLISTA-WDROZENIA.md)
>
> Obsługa: [instrukcja](docs/INSTRUKCJA.md) ·
> [ściągawka ucznia](docs/SCIAGAWKA-UCZEN.md) ·
> [ściągawka kuchni](docs/SCIAGAWKA-KUCHNIA.md)

---

## Spis treści

- [Najważniejsze cechy](#najważniejsze-cechy)
- [Role i przepływy](#role-i-przepływy)
- [Stos technologiczny](#stos-technologiczny)
- [Architektura w skrócie](#architektura-w-skrocie)
- [Szybki start](#szybki-start)
- [Pierwsze uruchomienie i konta](#pierwsze-uruchomienie-i-konta)
- [Panele](#panele)
- [Cykl życia zamówienia](#cykl-życia-zamówienia)
- [Konfiguracja](#konfiguracja)
- [Bezpieczeństwo w skrócie](#bezpieczeństwo-w-skrócie)
- [Prywatność i RODO](#prywatność-i-rodo)
- [Jak uruchomić testy](#jak-uruchomić-testy)
- [Jak zgłosić błąd bezpieczeństwa](#jak-zgłosić-błąd-bezpieczeństwa)
- [Wdrożenie produkcyjne](#wdrożenie-produkcyjne)
- [Struktura projektu](#struktura-projektu)
- [Dokumentacja](#dokumentacja)
- [Ograniczenia i dalszy rozwój](#ograniczenia-i-dalszy-rozwój)
- [Licencja](#licencja)

---

## Najważniejsze cechy

- **Trzy panele w jednej aplikacji**: uczeń, kuchnia, administrator.
- **Zero rejestracji i zero danych osobowych**: konta zakłada administrator,
  loginy i hasła są generowane losowo.
- **Kody QR do odbioru**: każde zamówienie ma krótki kod (`K7M2QP`) oraz
  nieprzejrzysty token QR (48 znaków hex) bez danych osobowych. Kuchnia
  może zeskanować QR kamerą, użyć czytnika USB albo wpisać kod ręcznie.
  QR działa tylko dla dzisiejszego zamówienia w statusie `ordered` i tylko
  raz — po wydaniu skan zwraca błąd.
- **Bezpieczne sesje**: tokeny 256-bit, w bazie tylko skrót SHA-256,
  ciasteczka `HttpOnly` + `SameSite=Strict`, opcjonalnie `Secure`.
- **Tokeny API (postkwantowe)**: krótkotrwałe tokeny podpisywane algorytmem
  **ML-DSA-65 (FIPS 204)**, 15 min dla klientów API, powiązane z sesją w bazie —
  logout i zmiana hasła unieważniają je natychmiast. Ziarno klucza w `pq.key`
  (0600, poza repozytorium).
- **Ochrona CSRF**: token per sesja + nagłówek `X-CSRF-Token` + kontrola
  pochodzenia żądania i `Sec-Fetch-Site`.
- **RBAC**: student, kitchen, admin; każdy endpoint ma jawny guard roli.
- **Hasła Argon2id** z losową solą; wymuszona zmiana hasła startowego.
- **Silne nagłówki bezpieczeństwa**: restrykcyjny CSP bez `inline`,
  `frame-ancestors 'none'`, `nosniff`, `no-referrer`, COOP/CORP, HSTS
  (tylko w trybie `tunnel`, bez `includeSubDomains` i `preload`).
- **Walidacja wejścia i parametryzowany SQL** (`sqlx`), limit ciała żądania
  64 KiB, limit prób logowania.
- **Dziennik zdarzeń** (audyt) z automatycznym czyszczeniem po 90 dniach
  oraz techniczne logi JSON w journald (bez haseł, tokenów i adresów IP
  poza zdarzeniami bezpieczeństwa).
- **Statystyki i wykresy aktywności**: zamówienia dziennie, utarg, rozkład
  godzinowy, statusy i najczęściej zamawiane pozycje — rysowane na canvasie
  bez zewnętrznych bibliotek.
- **Eksport CSV metadanych kont** (bez haseł), **twarde usuwanie kont**
  z zachowaniem historii zamówień („konto usunięte”, `user_id = NULL`)
  oraz **akcje masowe** (usuwanie/dezaktywacja do 500 kont) z
  re-autoryzacją hasłem admina, podglądem dwuetapowym i ochroną
  własnego konta/aktywnych administratorów.
- **Import uczniów z CSV** w formacie `klasa;liczba` (np. `1A;30`) bez
  imion i nazwisk; hasła startowe pokazywane wyłącznie raz.
- **Limity per konto i per IP** (konfigurowalne), limiter prób kodu
  odbioru, limiter błędnych haseł przy akcjach masowych, unieważnianie
  sesji i `/api/healthz` dla monitoringu.
- **Frontend bez build-stepu i bez CDN**: czysty HTML/CSS/JS, wszystko
  serwowane z tej samej domeny.
- **SQLite + WAL**: prosta, szybka i łatwa w backupie baza dla jednej
  stołówki; brak zewnętrznego serwera bazy danych.

## Role i przepływy

| Rola | Panel | Uprawnienia |
| --- | --- | --- |
| `student` | `/student` | przegląd menu, składanie zamówień, anulowanie własnego zamówienia w statusie `ordered`, podgląd własnych zamówień i QR, zmiana własnego hasła |
| `kitchen` | `/kitchen` | przegląd zamówień, wyszukiwanie po kodzie/QR, wydanie zamówienia (`ordered → issued`), oznaczanie płatności jako opłaconej, zarządzanie menu |
| `admin` | `/admin` | wszystko powyższe + statystyki, konta, reset haseł, ustawienia, audyt, pełne zarządzanie zamówieniami i menu |

Nie ma publicznej rejestracji. Uczeń nie podaje żadnych danych — dostaje
wydrukowany/wręczony login i hasło od administratora lub wychowawcy.

## Stos technologiczny

| Warstwa | Technologia | Uwagi |
| --- | --- | --- |
| Język | Rust 2024 edition | wymaga Rust 1.88+ |
| HTTP | Axum 0.7 / Tokio 1 | lekki, asynchroniczny serwer |
| Baza | SQLite (sqlx 0.8) | WAL, klucze obce, transakcje |
| Hasła | Argon2id (`argon2` 0.5) | losowa sól, domyślne parametry |
| Tokeny sesji | `rand` 0.9 + `sha3` + `hex` | sesje, CSRF, QR (skrót SHA3-256) |
| Podpis tokenów API | `ml-dsa` (ML-DSA-65 / FIPS 204) | postkwantowe podpisy tokenów dostępowych |
| QR | `qrcode` 0.14 (SVG) | generowany po stronie serwera |
| Czas | `chrono` + `chrono-tz` | UTC w bazie, doba `Europe/Warsaw` w statystykach |
| Frontend | HTML + CSS + vanilla JS | bez frameworka, bez CDN, bez build-stepu |
| Statyczne pliki | `tower-http::ServeDir` | tylko z katalogu `frontend/` |

## Architektura w skrócie

```text
Przeglądarka
   │  HTTPS (zalecane) / HTTP (tylko lokalnie)
   ▼
Axum Router
   ├─ nagłówki bezpieczeństwa (CSP, HSTS, COOP/CORP, …)
   ├─ origin_guard (Sec-Fetch-Site / Origin)
   ├─ limit ciała 64 KiB
   ├─ /api/auth/login, /api/public/info, /api/healthz  (publiczne)
   └─ middleware sesji + CSRF                  (chronione)
        ├─ /api/auth/*                        (każda zalogowana rola)
        ├─ /api/student/*                     (student)
        ├─ /api/staff/*                       (kitchen, admin)
        └─ /api/admin/*                       (admin)
   ▼
Handlery → sqlx → SQLite (baza.db, WAL)
   ▲
   └─ frontend/ (HTML, CSS, JS) serwowany przez ServeDir
```

Szczegóły warstw, kolejności middleware i przepływów opisuje
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Szybki start

### Wymagania

- Rust 1.88+ i Cargo
- Linux, macOS lub Windows (produkcyjnie zalecany Linux)
- brak zewnętrznej bazy danych — SQLite jest wbudowany

### Uruchomienie lokalne

```bash
git clone https://github.com/nrosa2009r-lgtm/zsl-order.git
cd zsl-order

# opcjonalnie: konfiguracja bazy i sesji
cp config.example.json config.json

# konfiguracja wdrożeniowa (tryb local, adres nasłuchu)
cp .env.example .env

cargo run
```

Domyślnie aplikacja uruchamia się w trybie `local` na `0.0.0.0:3000`.
Aby ograniczyć dostęp do tego samego komputera, ustaw w `.env`:

```dotenv
BIND_ADDR=127.0.0.1:3000
```

Aplikacja wypisze adres, np. `http://127.0.0.1:3000`. **Jednorazowe dane
startowego administratora nie są wypisywane w konsoli ani w logach** —
trafiają wyłącznie do pliku `admin_start.txt` z uprawnieniami `0600`:

```text
==============================================
ZSL ORDER - STARTOWE KONTO ADMINISTRATORA
==============================================
Login:  admin-xxxxxxxxxx
Hasło:  XXXXXXXXXXXXXXXX
...
```

Po pierwszym zalogowaniu system wymusi zmianę hasła, a plik
`admin_start.txt` zostanie automatycznie usunięty.

### Uruchomienie w Dockerze

Najszybszy wariant, bez instalowania Rusta:

```bash
docker compose up -d --build
docker compose exec zsl-order cat /data/admin_start.txt
```

Aplikacja: `http://<ADRES-SYSTEMU>:11000` (Docker mapuje port hosta 11000
na 3000 w kontenerze). Dla HTTPS w sieci lokalnej (kamera QR, brak
ostrzeżeń przeglądarki) — port **10000**:

```bash
SITE_HOST=<ADRES-SYSTEMU> docker compose \
  -f docker-compose.yml -f docker-compose.https.yml up -d
```

Pełna instrukcja — wolumeny, konfiguracja, kopie zapasowe, aktualizacja,
zaufanie certyfikatowi Caddy — w [docs/DOCKER.md](docs/DOCKER.md).

### Pierwsze kroki

1. Zaloguj się do `/admin` danymi z `admin_start.txt`.
2. Zmień hasło startowe (system wymusi to przed dostępem do panelu).
3. W zakładce **Konta** wygeneruj konta uczniów i kuchni albo zaimportuj
   uczniów z CSV (`klasa;liczba`, np. `1A;30`). Import nie przyjmuje imion
   ani nazwisk — klasa trafia do loginu i kodu konta.
4. **Zapisz jednorazowo wyświetlone hasła** — nie są przechowywane w
   postaci jawnej. Późniejszy eksport CSV zawiera tylko metadane kont
   (bez haseł); hasła można zapisać wyłącznie bezpośrednio po wygenerowaniu
   kont lub po resecie hasła.
5. Przekaż uczniom loginy i hasła w bezpieczny sposób (np. wydruk,
   koperta, szkolny dziennik elektroniczny — poza systemem).
6. W zakładce **Menu** uzupełnij ofertę, a w **Ustawieniach** nazwę
   stołówki, informację o płatności i limity zamówień.

## Pierwsze uruchomienie i konta

- Startowe konto administratora powstaje **tylko wtedy**, gdy w bazie nie ma
  żadnego konta z rolą `admin`.
- Login i hasło są losowe (hasło 18 znaków, gwarantowana litera i cyfra).
- Plik `admin_start.txt` ma uprawnienia `0600` (tylko właściciel), leży w
  katalogu `/var/lib/zsl-order` poza serwowanym `frontend/` (HTTP zwraca `404`) i jest
  usuwany po zmianie hasła przez administratora. Usuń go także ręcznie,
  jeśli zmiana hasła się nie powiedzie.
- Nowe konta (`student`, `kitchen`, `admin`) generuje administrator.
  Hasła są zwracane **tylko raz** w odpowiedzi API i nigdy nie są zapisywane
  jawnie.
- Każde nowe konto ma `must_change_password = 1`; do momentu zmiany hasła
  działa tylko `/api/auth/me`, `/api/auth/logout` i
  `/api/auth/change-password`.
- Administrator może resetować hasła (również jednorazowo) i dezaktywować
  konta. Dezaktywacja oraz zmiana roli unieważniają wszystkie sesje konta.
- Administrator nie może odebrać uprawnień własnemu kontu (ochrona przed
  przypadkowym zablokowaniem się).

## Panele

### Panel ucznia — `/student`

- menu pogrupowane według kategorii, ceny w PLN, alergeny (14 kodów UE
  z polskimi etykietami), dostępność,
- licznik „Zostało N szt.” i blokada zamówienia wyprzedanej pozycji,
- koszyk z ilościami (1–10 szt. na pozycję),
- wybór płatności przy odbiorze: gotówka lub karta,
- wybór przerwy (okna wydawania) i — gdy włączone — dnia odbioru
  z wyprzedzeniem (`order_days_ahead`); przy przyszłym dniu uczeń widzi
  ostrzeżenie, że stan magazynowy nie jest kontrolowany,
- opcjonalna godzina odbioru (`HH:MM`, musi mieścić się w oknie przerwy),
- potwierdzenie zamówienia z kodem odbioru i kodem QR,
- lista własnych zamówień, statusy, anulowanie tylko świeżego zamówienia,
- zmiana własnego hasła.

### Panel kuchni — `/kitchen`

- zamówienia otwarte (`ordered`), dzisiejsze lub wszystkie,
- karty zamówień z pozycjami, kwotą, sposobem płatności, dniem odbioru
  i przerwą,
- wyszukiwanie po krótkim kodzie lub tokenie QR,
- skaner QR kamery (`BarcodeDetector`, a gdy go brak — lokalny jsQR
  ładowany tylko na tej stronie) + ręczne pole (działa też z czytnikiem
  USB działającym jak klawiatura),
- zmiana statusu: zamówione → wydane (jednym przyciskiem „Wydaj
  i opłacone”); wydanie tylko w dniu odbioru,
- oznaczenie płatności jako opłaconej,
- zarządzanie menu (dodawanie, edycja, ukrywanie pozycji),
- dzienny stan magazynowy: `−1`/`+1`/„Bez limitu”, domyślny stan na
  nowy dzień i automatyczny reset,
- raport dnia z rozbiciem na przerwy.

### Panel administratora — `/admin`

- przerwy (okna wydawania): dodawanie, edycja, wyłączanie i usuwanie
  nieużywanych; przerwy z historią wyłącza się, aby raporty zachowały
  nazwę,
- statystyki: konta, zamówienia dzisiaj, utarg dzisiejszy, otwarte
  zamówienia, oczekujące płatności, dostępne pozycje menu, aktywne sesje,
- wykresy aktywności za 7/14/30/90 dni: liczba zamówień, utarg dzienny,
  rozkład godzinowy, statusy i najczęściej zamawiane pozycje,
- generowanie kont (1–100 jednorazowo) z jednorazowymi hasłami,
- lista kont z filtrami (rola, aktywność, szukanie po loginie/kodzie),
- aktywacja/dezaktywacja, zmiana roli, reset hasła, **twarde usunięcie
  konta** (wraz z zamówieniami i sesjami; z zabezpieczeniem przed usunięciem
  siebie i ostatniego aktywnego administratora),
- eksport CSV **metadanych** kont (bez haseł; hasła tylko jednorazowo po
  wygenerowaniu lub resecie) oraz jednorazowy plik CSV z hasłami
  startowymi budowany w przeglądarce,
- pełne zarządzanie menu,
- wszystkie zamówienia i ręczna korekta statusów/płatności,
- ustawienia stołówki i limitów,
- dziennik audytu (ostatnie 200 wpisów, maks. 500).

## Cykl życia zamówienia

```text
                 ┌──────────────┐
                 │   ordered    │  (uczeń może anulować)
                 └──────┬───────┘
                        │ kuchnia wydaje
                        ▼
                 ┌──────────────┐
                 │   issued     │  płatność automatycznie = paid
                 └──────────────┘

      zamknięte bez wydania:
                 ordered → cancelled   (uczeń przed wydaniem lub admin)
                 ordered → uncollected (koniec przerwy + pickup_limit_minutes)
```

Płatność: `unpaid` → `paid`. Kuchnia może tylko oznaczyć `paid`; admin może
ustawić oba stany. Wydanie zamówienia automatycznie ustawia `paid`
i zapisuje `issued_at`. Zamówienie nieodebrane jest osobnym statusem
`uncollected`; administrator może je skorygować na `issued`.

## Konfiguracja

Konfiguracja jest podzielona na dwa pliki:

- `.env` — ustawienia wdrożeniowe i granica zaufania (wzór: `.env.example`),
- `config.json` — ustawienia bazy, puli połączeń i sesji (wzór:
  `config.example.json`). Plik nie zawiera sekretów.

`.env` jest ignorowany przez Git. Gdy ta sama wartość występuje w obu
plikach, pierwszeństwo ma `.env`.

### `.env` — tryb wdrożenia

| Zmienna | Domyślnie | Znaczenie |
| --- | --- | --- |
| `DEPLOY_MODE` | `local` | `local` (sieć szkolna, HTTP) lub `tunnel` (Cloudflare Tunnel) |
| `BIND_ADDR` | `0.0.0.0:3000` (`local`), `127.0.0.1:3000` (`tunnel`) | adres nasłuchu; w `tunnel` dozwolony tylko loopback |
| `TRUSTED_PROXIES` | `127.0.0.1,::1` | IP/CIDR proxy, którym wolno przekazać `CF-Connecting-IP` |
| `PUBLIC_URL` | brak | publiczny adres, np. `https://zsl.example.com`; wymagany w `tunnel` |
| `COOKIE_SECURE` | `auto` | `auto`, `true` lub `false`; w `tunnel` zawsze `true` |

W trybie `local` nagłówek `CF-Connecting-IP` jest ignorowany, a adres
klienta pochodzi z gniazda TCP. W trybie `tunnel` jest honorowany tylko
wtedy, gdy połączenie przyszło z adresu z `TRUSTED_PROXIES`.

### `config.json` — baza i sesje

| Pole | Domyślnie | Zakres / znaczenie |
| --- | --- | --- |
| `max_connections` | `16` | 1–128, rozmiar puli SQLite |
| `db_url` | `sqlite://baza.db` | ścieżka/URL bazy; akceptowane też `baza.db` |
| `session_hours` | `12` | 1–720, czas życia sesji |
| `login_max_failures` | `10` | 3–50, limit nieudanych logowań na parę konto+IP |
| `login_ip_max_failures` | `300` | 10–100000, wysoki limit na wspólny adres IP |
| `login_window_minutes` | `10` | 1–1440, okno liczenia nieudanych logowań |
| `login_lockout_minutes` | `15` | 1–1440, czas blokady po przekroczeniu limitu |
| `pickup_max_failures` | `8` | 3–50, limit nieudanych kodów odbioru na konto personelu |
| `pickup_ip_max_failures` | `100` | 10–100000, limit nieudanych kodów na IP |
| `pickup_window_minutes` | `10` | 1–1440, okno liczenia prób kodu odbioru |
| `pickup_lockout_minutes` | `15` | 1–1440, czas blokady po przekroczeniu limitu |

Limity działają w pamięci i zerują się po restarcie. Głównym limitem jest
blokada pary **konto + IP**; limit per IP jest celowo wysoki, bo uczniowie
w szkole często wychodzą do internetu przez jeden publiczny adres. W trybie `tunnel`
adresem IP jest `CF-Connecting-IP` (o ile proxy przekazało poprawną wartość).

Uwagi:

- Dla zgodności ze starszą wersją nadal odczytywane są pola `ip`, `port`
  i `secure_cookies` z `config.json`, ale `.env` ma nad nimi
  pierwszeństwo. Nowe instalacje powinny używać `.env`.
- `max_connections` większy niż potrzeby nie przyspiesza SQLite — to baza
  jednego pliku; 8–16 wystarcza dla stołówki.
- Po ustawieniu `COOKIE_SECURE=true` logowanie musi odbywać się przez
  HTTPS, inaczej przeglądarka nie wyśle ciasteczka.
- Konfiguracja jest czytana odpornie: brakujące lub nieprawidłowe pola
  dostają bezpieczne wartości domyślne.
- W trybie `tunnel` aplikacja odmówi startu, jeśli `BIND_ADDR` nie jest
  adresem pętlowym albo brakuje `PUBLIC_URL`.

## Bezpieczeństwo w skrócie

- Hasła: **Argon2id**, losowa sól, domyślne parametry (19 MiB, 2 iteracje).
- Sesje: 32 losowe bajty → 64 znaki hex; w bazie tylko SHA-256.
- Ciasteczko: `HttpOnly`, `SameSite=Strict`, `Path=/`; `Secure` zależnie
  od `COOKIE_SECURE` (w trybie `tunnel` zawsze).
- CSRF: token 32 bajty na sesję, wymagany w `X-CSRF-Token` dla metod
  zmieniających stan; porównanie w czasie stałym. Dodatkowo `Origin` musi
  zgadzać się z `PUBLIC_URL` lub bieżącym `Host` (w `local`), a w `tunnel`
  `Host` musi wskazywać `PUBLIC_URL` albo loopback.
- Token API: ML-DSA-65 (postkwantowy, FIPS 204), TTL 15 min, ziarno klucza `pq.key` (0600); każdy token ma wiersz
  w `sessions`, więc logout/zmiana hasła/dezaktywacja unieważnia go
  natychmiast. Bearer nie wymaga CSRF; `origin_guard` nadal działa.
- Dodatkowo: blokada `Sec-Fetch-Site: cross-site` i niezgodnego `Origin`.
- RBAC na każdym endpoincie; brak dostępu po ID do cudzych zamówień.
- Rate limiting logowania: 10 błędów na parę konto+IP / 300 na IP w 10 min
  → blokada 15 min; brak ujawniania, czy login istnieje (wyrównanie czasu
  dummy hash).
- Walidacja długości i formatów, parametryzowany SQL, limit 64 KiB.
- CSP bez `inline`, `frame-ancestors 'none'`, `nosniff`, `no-referrer`,
  `Permissions-Policy`, COOP/CORP; HSTS i `upgrade-insecure-requests` tylko
  w trybie `tunnel`.
- Audyt zdarzeń bez danych osobowych; 90 dni retencji.
- QR to losowy token 192-bit; krótki kod jest tylko wygodą i wymaga
  zalogowanego pracownika.

Pełna analiza, w tym ograniczenia i checklista wdrożeniowa:
[docs/SECURITY.md](docs/SECURITY.md).

## Prywatność i RODO

Projekt stosuje **minimalizację danych i pseudonimizację**, a nie
„anonimowość” w sensie prawnym. System nie zbiera danych osobowych
uczniów, ale jeśli szkoła przechowuje gdzieś mapowanie losowego loginu na
konkretną osobę, to po stronie szkoły mogą powstać dane osobowe.

- Brak pól: imię, nazwisko, e-mail, telefon, adres, klasa, data urodzenia,
  zdjęcie, dane karty.
- Uczeń = losowy login + pseudonimowy kod (`UCZ-AB12C`).
- Zamówienie zawiera identyfikator techniczny konta, pozycje (nazwa i cena
  w momencie zakupu), kwotę, sposób i status płatności, godzinę odbioru oraz
  znaczniki czasu.
- QR zawiera wyłącznie losowy token — bez loginu i danych ucznia.
- Adresy IP nie są zapisywane w bazie; limiter logowania działa w pamięci.
- Logi techniczne to JSON w journald (metoda, ścieżka, status i czas
  odpowiedzi) — bez nagłówków, ciasteczek, tokenów i ciał żądań. IP
  występuje tylko w zdarzeniach bezpieczeństwa (nieudane logowanie,
  blokada limitera), a zamiast loginu zapisywane jest ID konta.
- Audyt zawiera identyfikator konta, typ zdarzenia i techniczny opis.

Przed wdrożeniem szkoła powinna określić podstawę prawną, okres
przechowywania zamówień, zasady dostępu i ewentualną ocenę skutków dla
ochrony danych (DPIA). Szczegóły i rekomendacje:
[docs/PRIVACY.md](docs/PRIVACY.md).

## Jak uruchomić testy

```bash
cargo fmt --all --check                  # formatowanie
cargo clippy --all-targets -- -D warnings # analiza statyczna bez ostrzeżeń
cargo test --locked                      # testy jednostkowe
cargo audit                              # podatności w zależnościach
cargo deny check                         # licencje, źródła, duplikaty
cargo build --locked                     # binarka do smoke testów
```

Testy jednostkowe obejmują m.in. roundtrip hasła Argon2, losowość tokenów,
porównanie w czasie stałym, roundtrip token API (ML-DSA-65) i odrzucenie złego
sekretu/wygaśnięcia, walidację godziny odbioru oraz escapowanie CSV.
Testy end-to-end (API + role + CSRF + token API (ML-DSA-65) + QR + statystyki + eksport +
usuwanie kont) wykonuje się na izolowanej kopii bazy; opis
w [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md#11-testy-i-smoke-test).

Skrypty smoke są w katalogu [`scripts/`](scripts/):

```bash
cargo build
scripts/smoke-modes.sh       # tryby local/tunnel, nagłówki, start
scripts/smoke-hardening.sh   # hasła, import CSV, IDOR, RBAC, limity, sesje
scripts/test-migrations.sh   # pusta baza + baza legacy, class_group
scripts/smoke-orders.sh      # idempotencja, wyścigi, płatności, QR, raport/CSV
scripts/smoke-backup.sh      # kopia, integralność, retencja
scripts/smoke-logs.sh        # logi JSON, brak sekretów i danych wrażliwych
scripts/smoke-bulk-users.sh  # masowe usuwanie/dezaktywacja, re-autoryzacja, 409
```

Ten sam zestaw uruchamia GitHub Actions (`.github/workflows/ci.yml`):
`cargo fmt --check`, `clippy -D warnings`, `cargo test`, wszystkie smoke
testy, `cargo audit` oraz `cargo deny check` z regułami z `deny.toml`.

Skrypty tworzą izolowaną bazę w `/tmp/opencode`, same generują konta i
**nie zawierają żadnych prawdziwych danych**. Nie uruchamiaj ich na
prawdziwej instancji.

> **Uwaga:** dane logowania używane w skryptach testowych (np.
> `admin-test` / testowe hasło) są **wyłącznie testowe**. Nie uruchamiaj
> tych skryptów na prawdziwej instancji i nigdy nie używaj testowych
> danych logowania w środowisku produkcyjnym.

## Jak zgłosić błąd bezpieczeństwa

**Nie otwieraj publicznego issue ani nie opisuj podatności w dyskusji.**
Użyj prywatnego zgłoszenia w zakładce **Security → Report a vulnerability**
w repozytorium GitHub (GitHub Security Advisories). Jeśli ta funkcja jest
niedostępna, skontaktuj się z administratorem projektu prywatnym kanałem
ustalonym przez szkołę.

W zgłoszeniu podaj:

- wersję lub commit (`git rev-parse HEAD`),
- tryb wdrożenia (`local` / `tunnel`) i sposób dostępu (HTTP/HTTPS),
- kroki odtworzenia i oczekiwany/rzeczywisty rezultat,
- wpływ na poufność, integralność i dostępność,
- minimalny proof-of-concept **bez prawdziwych danych uczniów, haseł,
  tokenów i adresów**.

Nie wysyłaj sekretów, zrzutów bazy ani danych osobowych. Jeśli musisz
pokazać log, usuń z niego adresy IP, identyfikatory sesji i tokeny.

Zasady:

- zgłoszenie jest poufne do czasu publikacji poprawki,
- potwierdzenie przyjęcia i wstępna ocena — w miarę możliwości w ciągu
  kilku dni roboczych,
- naprawa trafia do bieżącej gałęzi razem z testem regresyjnym,
- publiczne ujawnienie szczegółów po wydaniu poprawki, w porozumieniu
  ze zgłaszającym,
- w zakresie są błędy w kodzie, konfiguracji i dokumentacji; poza
  zakresem — problemy infrastruktury szkoły, Cloudflare i przeglądarek.

## Wdrożenie produkcyjne

Minimalny, bezpieczny scenariusz:

1. Zbuduj release: `cargo build --release`.
2. Utwórz dedykowanego użytkownika systemowego i katalog `/opt/zsl-order`.
3. Skopiuj binarkę, `frontend/` i `config.example.json` → `config.json`.
4. Ustaw `ip: 127.0.0.1`, `secure_cookies: true`, uruchom za Nginx/Caddy
   z TLS.
5. Uruchom jako usługa systemd z `UMask=0077`, `NoNewPrivileges=yes`,
   `ProtectSystem=strict`.
6. Odbierz dane startowego admina, zaloguj się, zmień hasło (plik zniknie).
7. Skonfiguruj `zsl-order backup` i timer systemd
   (`deploy/systemd/zsl-order-backup.timer`), a kopie wysyłaj poza serwer.

Gotowe przykłady systemd i Nginx, backup, aktualizacja i checklista:
[docs/DEPLOYMENT.md](docs/DEPLOYMENT.md).

## Struktura projektu

```text
zsl-order/
├── Cargo.toml
├── Cargo.lock
├── Dockerfile             # obraz dwuetapowy (build + runtime)
├── docker-compose.yml     # uruchomienie kontenera (HTTP, port 11000)
├── docker-compose.https.yml  # nakładka HTTPS z Caddy
├── config.example.json
├── README.md
├── docs/
│   ├── API.md
│   ├── ARCHITECTURE.md
│   ├── DATABASE.md
│   ├── DEPLOYMENT.md
│   ├── DOCKER.md
│   ├── PRIVACY.md
│   └── SECURITY.md
├── frontend/
│   ├── login.html / login.js
│   ├── student.html / student.js
│   ├── kitchen.html / kitchen.js
│   ├── admin.html / admin.js
│   ├── common.js          # API, CSRF, dialogi, formatowanie
│   ├── staff-common.js    # wspólne UI kuchni i admina
│   ├── charts.js          # wykresy canvas bez zależności
│   └── style.css
└── src/
    ├── main.rs            # router, nagłówki, origin guard, start
    ├── config.rs          # config.json
    ├── state.rs           # AppState
    ├── db.rs              # schemat, seed, audyt, bootstrap admina
    ├── auth.rs            # sesje cookie, token API (ML-DSA-65), CSRF, role, limiter
    ├── security.rs        # Argon2, tokeny, kody, sekret pq.key
    ├── logging.rs         # tracing JSON na stdout (journald)
    ├── util.rs            # czas, walidacje
    ├── error.rs           # spójne błędy JSON
    └── handlers/
        ├── auth.rs
        ├── public.rs
        ├── menu.rs
        ├── orders.rs
        └── admin.rs
```

Aplikacja nie tworzy katalogu `logs/`. Logi to JSON na stdout, który
systemd zapisuje w journald; ogranicz go przez `SystemMaxUse` i
`MaxRetentionSec` (przykład w [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md)).
`pq.key` — ziarno klucza ML-DSA-65 do tokenów API — powstaje przy pierwszym
uruchomieniu z uprawnieniami `0600`.

## Dokumentacja

| Dokument | Zawartość |
| --- | --- |
| [docs/API.md](docs/API.md) | pełny opis endpointów, modeli, błędów i przykładów `curl` |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | moduły, middleware, przepływy, decyzje projektowe |
| [docs/SECURITY.md](docs/SECURITY.md) | model zagrożeń, mechanizmy ochrony, ograniczenia, checklista |
| [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) | systemd, Nginx/TLS, backup, aktualizacje, monitoring |
| [docs/DOCKER.md](docs/DOCKER.md) | uruchomienie w kontenerze, HTTPS przez Caddy, wolumeny, kopie zapasowe |
| [docs/DATABASE.md](docs/DATABASE.md) | schemat SQL, indeksy, ustawienia, zapytania operacyjne |
| [docs/PRIVACY.md](docs/PRIVACY.md) | zakres danych, pseudonimizacja, retencja, RODO |
| [docs/INSTRUKCJA.md](docs/INSTRUKCJA.md) | pełna instrukcja obsługi: instalacja, konfiguracja, konta, kuchnia, admin, backup, Cloudflare, FAQ, checklista |
| [docs/CHECKLISTA-WDROZENIA.md](docs/CHECKLISTA-WDROZENIA.md) | checklista przed pilotażem, produkcją i włączeniem tunelu |
| [docs/SCIAGAWKA-UCZEN.md](docs/SCIAGAWKA-UCZEN.md) | jednostronicowa ściągawka dla ucznia do wydruku |
| [docs/SCIAGAWKA-KUCHNIA.md](docs/SCIAGAWKA-KUCHNIA.md) | jednostronicowa ściągawka dla kuchni do wydruku |
| [docs/RELEASE.md](docs/RELEASE.md) | procedura wydania, tagowanie, rollback i wydanie awaryjne |
| [CHANGELOG.md](CHANGELOG.md) | historia zmian w formacie Keep a Changelog |

## Ograniczenia i dalszy rozwój

- SQLite i jedna instancja aplikacji — rozwiązanie dla jednej stołówki;
  nie należy udostępniać pliku bazy wielu instancjom przez NFS.
- Brak płatności online i integracji z kartą — celowo, aby nie dotykać
  danych płatniczych.
- Brak wysyłki e-mail/SMS i brak samoobsługowego resetu hasła — celowo,
  aby nie zbierać danych kontaktowych.
- Limiter logowania działa w pamięci i zeruje się po restarcie; przy
  wdrożeniu za reverse proxy widzi adres proxy (patrz dokumentacja wdrożenia).
- Krótki kod odbioru ma ok. 28 bitów entropii; jest przeznaczony wyłącznie
  dla zalogowanego personelu, a nie jako publiczny sekret.
- Brak wbudowanego harmonogramu retencji zamówień — administrator powinien
  ustalić i okresowo wykonywać politykę usuwania/anonymizacji.
- Migracje `sqlx` są wbudowane w binarkę i działają przy starcie; przed
  aktualizacją zawsze wykonuj kopię pliku bazy (procedura w
  [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md)).
- Brak MFA dla kont administracyjnych; zalecane silne, unikalne hasła
  i ograniczenie dostępu sieciowego.
- Hasła nie są odzyskiwalne z bazy (tylko Argon2id). Eksport metadanych
  CSV nie zawiera haseł; osobny, jednorazowy plik z hasłami startowymi
  powstaje wyłącznie w przeglądarce administratora i trzeba go
  zabezpieczyć oraz zniszczyć po przekazaniu uczniom.
- Logi techniczne w journald nie mają wbudowanego limitu rozmiaru po
  stronie aplikacji — administrator ustawia `SystemMaxUse` i
  `MaxRetentionSec` w journald (np. 30 dni). Logi nie zawierają haseł,
  tokenów sesji, ciasteczek ani ciał żądań; IP pojawia się wyłącznie w
  zdarzeniach bezpieczeństwa.

## Licencja

Projekt jest udostępniany na licencji **MIT** — pełny tekst w pliku
[LICENSE](LICENSE). Copyright (c) 2026 **natan-rosa**. Autorem
i właścicielem praw autorskich jest **natan-rosa**.

Licencja MIT obejmuje kod aplikacji, dokumentację i skrypty w tym
repozytorium. Pliki źródłowe (Rust, JavaScript, CSS, HTML, skrypty
powłoki, jednostki systemd i workflow CI) mają nagłówek
`SPDX-License-Identifier: MIT`. Biblioteki stron trzecich zachowują
własne licencje — wykaz znajduje się w
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) (np. dołączony jsQR
1.4.0 jest na licencji Apache-2.0).
