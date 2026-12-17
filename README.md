# MotoTrack

Peta live, rute dan navigasi, obrolan, intercom, garasi, dan Hall of Fame untuk grup riding. Server, web, dan inti aplikasi Android ditulis dalam Rust.

Dipakai di <https://ride.fortunamj.com>. Aplikasi Android: <https://ride.fortunamj.com/mototrack.apk>.

## Isi

| Folder | Isi |
| --- | --- |
| `crates/shared` | Protokol, tipe API, pemandu navigasi, dan mesin pemeriksa ride |
| `crates/server` | API, WebSocket, relay suara, dan pemeriksaan sertifikat HP (axum, Postgres) |
| `crates/web` | Tampilan (Leptos, MapLibre), dipakai di browser dan di dalam aplikasi Android |
| `crates/device` | Inti aplikasi Android: rekam ride, kirim saat ada sinyal, posisi live, navigasi, intercom |
| `android` | Kulit Kotlin: GPS, sensor, audio Bluetooth, notifikasi |
| `tools/catalog` | Pembuat database motor (merek, tipe, logo) |

## Cara ride diperiksa

Aplikasi fake GPS cuma bisa memalsukan posisi. Ride asli meninggalkan jejak lain, dan semuanya dicocokkan:

1. **Kunci di chip keamanan HP.** Tiap potongan rekaman ditandatangani kunci yang tidak bisa disalin keluar. Sertifikatnya membuktikan ke server bahwa yang merekam adalah aplikasi ini, di HP dengan bootloader terkunci. Daftar sertifikat yang dicabut Google ikut dicek.
2. **Rantai data.** Potongan rekaman saling mengunci, jadi tidak bisa disisipi, dihapus, atau diedit.
3. **Sensor.** Getaran dan putaran HP harus cocok dengan gerakan di peta, sinyal satelit harus bervariasi seperti aslinya, jam GPS harus sejalan dengan jam server, dan rute tidak boleh sama persis dengan ride lain.

Hanya ride berstatus Terverifikasi yang masuk Hall of Fame. Yang tidak bisa dideteksi: HP yang dibawa kendaraan lain, dan pemancar sinyal GPS palsu.

## Intercom

Suara dikirim lewat internet (Opus, 24 kbit/s, diam tidak memakai data) dan keluar di headset Bluetooth helm sebagai panggilan biasa. Semua merek bisa saling ngobrol, tapi perlu sinyal data.

## Rute dan navigasi

Rute dihitung [Valhalla](https://valhalla.github.io/valhalla/) untuk motor, tanpa jalan tol. Bawaannya server publik gratis milik [FOSSGIS](https://fossgis.de), yang meminta pemakaian wajar: server MotoTrack mengirim satu permintaan dalam satu waktu dan menyimpan hasilnya selama satu jam. Untuk pemakaian ramai, jalankan Valhalla sendiri dan isi `VALHALLA_URL`.

Pemandu belokan berjalan di HP, termasuk saat layar mati. Navigasi saja tidak membagikan posisi ke siapa pun.

Jalan populer di peta baru muncul setelah dilewati minimal tiga orang berbeda, supaya rumah dan kebiasaan seseorang tidak terbaca dari peta.

## Menjalankan

Perlu Rust, [trunk](https://trunkrs.dev), dan Postgres.

```sh
cd crates/web && trunk build --release && cd ../..
DATABASE_URL=postgres://user:pass@localhost/mototrack cargo run -p moto-server
```

| Variabel | Arti | Bawaan |
| --- | --- | --- |
| `DATABASE_URL` | Koneksi Postgres | wajib |
| `DB_SCHEMA` | Schema yang dipakai | `moto` |
| `APP_CERT_SHA256` | Sidik jari kunci penanda tangan APK, pisahkan dengan koma | kosong: tidak ada HP yang terverifikasi |
| `VALHALLA_URL` | Server rute | server publik FOSSGIS |
| `LISTEN` | Alamat server | `127.0.0.1:4000` |
| `WEB_DIR` | Hasil `trunk build` | `dist` |

Tes: `TEST_DATABASE_URL=... cargo test -p moto-shared -p moto-server -p moto-device`. Tanpa variabel itu, tes yang butuh database dilewati.

Android: `cargo install cargo-ndk`, pasang target `aarch64-linux-android` dan `armv7-linux-androideabi`, isi `android/local.properties` (`sdk.dir`, `RELEASE_STORE_FILE`, `RELEASE_STORE_PASSWORD`, `RELEASE_KEY_ALIAS`), lalu `./gradlew assembleRelease` di folder `android`.

Rilis ke server: `tools/release.sh`.

## Sumber data

Peta: [OpenFreeMap](https://openfreemap.org), © OpenMapTiles, data © OpenStreetMap. Rute: Valhalla di server FOSSGIS. Pencarian tempat: [Photon](https://photon.komoot.io). Cuaca: [Open-Meteo](https://open-meteo.com) (CC BY 4.0). Daftar motor sebagian dari Wikidata (CC0). Logo merek milik pemiliknya masing-masing.
