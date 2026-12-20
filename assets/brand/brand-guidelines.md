# Gravhive — Pedoman Logo & Identitas Visual

> Panduan ringkas penggunaan kit logo resmi **Gravhive** (`ghive` / `ghived`). Seluruh master SVG sudah berupa kurva outline murni (tanpa teks live, filter, mask, maupun gradien) dan lulus audit teknis `svg_audit.py` **100/100**.

## 1. Logo & Hierarki Varian

- **Logo Utama — Dual-Slot Hex (B)**: dua bracket heksagonal simetris 180° yang saling mengunci di sekitar inti heksagon aktif berwarna Ember Copper (`#D95D2B`). Merepresentasikan struktur *hive* dan mekanisme *zero-downtime dual-slot reload*.
- **Logo Alternatif — Gravity Triad (C)**: tiga bilah solid simetris 120° mengelilingi ruang segitiga sama sisi tegak dengan satu bilah aksen `#D95D2B`. Digunakan untuk kebutuhan sekunder, stiker, kampanye, atau sub-identitas orkestrasi/cluster (tersimpan di `alternative/`).
- **Ejaan resmi wordmark**: **`Gravhive`** (huruf kapital hanya pada `G`).

### Struktur File (`assets/brand/`)

| Lokasi | Isi | Penggunaan |
|---|---|---|
| `gravhive-symbol*.svg` | Master simbol B (`light`, `dark` yang ditipiskan optis, `small` untuk 16–24 px, `small-dark`, `on-tile`) | Ikon UI, README, avatar, cetak vektor |
| `gravhive-horizontal*.svg` | Lockup horizontal B + wordmark (`light`, `dark`) | Header website, README, dokumentasi |
| `gravhive-stacked*.svg` | Lockup bertumpuk B + wordmark (`light`, `dark`) | Hero docs, slide, poster, badge |
| `gravhive-wordmark*.svg` | Wordmark saja (`light`, `dark`) | Saat simbol sudah tampil di dekatnya |
| `variants/` | Varian 1 warna (`black`, `white`, `mono-d95d2b`), `square`, `favicon`, `app-icon` (SVG + PNG) | Cetak monokrom, watermark, media sosial |
| `png/` | Ekspor PNG transparan resolusi tinggi (16–1200 px) | Deck presentasi, GitHub, OG image |
| `web/` | `favicon.ico` (16/32/48), `favicon.svg`, `favicon-16/32/48.png`, `apple-touch-icon.png`, `icon-192.png`, `icon-512.png`, `maskable-512.png`, `site.webmanifest`, `head-snippet.html` | Website, docs site, PWA |
| `alternative/` | Kit mini lengkap untuk **Gravity Triad (C)** beserta `variants/` dan `png/` | Opsi alternatif / sub-identitas |
| `presentation/` | `board.html` & `slides/slide-01..08.png` | Presentasi visual & mockup industri software |

## 2. Ruang Aman (Clear Space)

Sisakan ruang kosong minimal **1 × `u`** di seluruh sisi logo, dengan **`u` = lebar sisi inti heksagon tengah** (sekitar **18%** tinggi simbol) pada simbol maupun lockup. Ruang aman selalu mengikuti skala logo, bukan jarak piksel tetap.

## 3. Ukuran Minimum

| Varian | Layar | Cetak |
|---|---|---|
| Lockup horizontal | `96 px` lebar | `25 mm` lebar |
| Lockup stacked | `72 px` lebar | `20 mm` lebar |
| Simbol standar (`gravhive-symbol.svg`) | `24 px` | `8 mm` |
| Simbol kecil (`gravhive-symbol-small.svg` / `web/favicon.svg`) | `16 px` | `6 mm` |

> Untuk latar belakang gelap, selalu gunakan file `*-dark.svg` (goresan sedikit ditipiskan untuk mengkompensasi efek *irradiation* putih di atas gelap).

## 4. Warna Resmi

Palet terbatas pada satu ramp netral graphite dan satu aksen solid **Ember Copper** (bebas ungu/lavender, bebas gradien).

| Peran | Nama | HEX | RGB | CMYK (approx.) |
|---|---|---|---|---|
| Aksen grafis / ikon | **Ember Copper** | `#D95D2B` | `217, 93, 43` | `0, 57, 80, 15` |
| Aksen teks di latar terang | **Ember Rust** | `#B84318` | `184, 67, 24` | `0, 64, 87, 28` |
| Aksen teks di latar gelap | **Ember Glow UI** | `#E8703F` | `232, 112, 63` | `0, 52, 73, 9` |
| Teks / tile gelap utama | **Graphite Ink** | `#111315` | `17, 19, 21` | `19, 10, 0, 92` |
| Surface gelap UI | **Carbon Surface** | `#1A1D21` | `26, 29, 33` | `21, 12, 0, 87` |
| Teks sekunder (terang) | **Slate Muted** | `#59606B` | `89, 96, 107` | `17, 10, 0, 58` |
| Teks sekunder (gelap) | **Silver Muted** | `#9AA2AE` | `154, 162, 174` | `11, 7, 0, 32` |
| Putih reversed / kanvas terang | **Cloud Off-White** | `#F5F6F7` | `245, 246, 247` | `1, 0, 0, 3` |
| Hitam cetak | **Print Black** | `#111111` | `17, 17, 17` | `0, 0, 0, 93` |

### Kontras WCAG Terverifikasi

- `Graphite Ink` di atas `White`: **18.62:1** (AAA) · di atas `Cloud`: **17.21:1** (AAA)
- `Cloud` di atas `Graphite Ink`: **17.21:1** (AAA)
- `Ember Copper` di atas `Graphite Ink`: **4.92:1** (AA teks & grafis)
- `Ember Copper` di atas `White`: **3.78:1** (AA untuk objek grafis/ikon ≥ 3:1 — **jangan** dipakai untuk teks kecil di atas putih)
- `Ember Rust` (`#B84318`) di atas `White`: **5.45:1** (AA) · di atas `Cloud`: **5.04:1** (AA)
- `Ember Glow UI` (`#E8703F`) di atas `Graphite Ink`: **6.05:1** (AA)
- `Slate Muted` di atas `White`: **6.34:1** (AA) · `Silver Muted` di atas `Graphite Ink`: **7.23:1** (AAA)

**Pasangan latar yang disetujui**: warna penuh di atas putih/Cloud · versi `*-dark.svg` di atas Graphite/Carbon · hitam murni (`*-black.svg`) di atas putih · putih murni (`*-white.svg`) di atas gelap atau `#D95D2B`.

## 5. Tipografi Pendamping

- **Wordmark**: dibangun sebagai path geometris kustom (`v` sudut 75° dengan koreksi optis stem diagonal `16` vs vertikal `18`, `e` terminal 30°, `G` bukaan -45°). **Jangan** mengetik ulang wordmark dengan font sistem.
- **UI & dokumentasi**: sans-serif geometris netral (mis. `Inter` atau system stack `-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`).
- **CLI / terminal / kode**: monospace (`JetBrains Mono`, `ui-monospace`, `SFMono-Regular`).

## 6. Larangan Penggunaan

- Jangan meregangkan, memipihkan, atau memutar logo.
- Jangan menambahkan bayangan, glow, outline tambahan, gradien, atau warna di luar palet (khususnya ungu/neon).
- Jangan mengubah proporsi atau jarak antara simbol dan wordmark di dalam lockup.
- Jangan menempelkan versi `gravhive-symbol.svg` berwarna gelap langsung di atas latar gelap (gunakan `gravhive-symbol-dark.svg`).
- Jangan mencampur elemen Dual-Slot Hex (B) dan Gravity Triad (C) dalam satu komposisi lockup.

## 7. Cuplikan Integrasi Opsional

> `README.md` dan `src/tui.rs` **tidak** diubah otomatis oleh kit ini. Berikut snippet siap pakai bila ingin dipasang ke repo:

### Header `README.md` (adaptif light/dark GitHub)

```html
<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/brand/gravhive-horizontal-dark.svg">
    <img src="./assets/brand/gravhive-horizontal.svg" alt="Gravhive" width="320">
  </picture>
</p>
```

### Web & PWA (`assets/brand/web/head-snippet.html`)

```html
<link rel="icon" href="/favicon.ico" sizes="48x48">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="manifest" href="/site.webmanifest">
<meta name="theme-color" content="#111315">
```

### Referensi Aksen TUI (`src/tui.rs`)

Jika nanti ingin menyelaraskan tema terminal `ghive`:
- Border aktif / aksen utama: `Color::Rgb(217, 93, 43)` (`#D95D2B`)
- Teks sekunder / metadata: `Color::Rgb(154, 162, 174)` (`#9AA2AE`)
- Panel header / background gelap (bila truecolor): `Color::Rgb(17, 19, 21)` (`#111315`)

## 8. Catatan Merek Dagang

Sebelum penggunaan komersial luas atau registrasi resmi, lakukan **reverse image search** dan penelusuran merek dagang di yurisdiksi terkait bersama profesional hukum kekayaan intelektual. Kit ini merupakan hasil desain orisinal geometris, tetapi **bukan** jaminan kebebasan merek dagang (*trademark clearance*).
