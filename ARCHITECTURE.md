# Vibe Aim — архитектура первой рабочей версии

Статус: **реализация в workspace присутствует; контракты G0 остаются ориентиром;
Windows runtime не подтверждён**. Крейты `vibe_core`, `vibe_render`, `vibe_store`,
`vibe_platform_win`, `vibe_editor`, `vibe_app` содержат код. В рамках этого обновления
документа сборка и тесты **не запускались**, поэтому результаты проверок здесь не
заявляются. Документ сверен с исходниками и фиксирует расхождения «документ ↔ код»,
обязательные правила и gates. Источник требований — [APP_SPEC.md](APP_SPEC.md) и
[DEVELOPMENT_PLAN.md](DEVELOPMENT_PLAN.md). Сводка — раздел `Review resolution` в конце;
пункты, требующие Windows runtime, помечены явно. Обновление от 2026-12-06 (сверено с
source): `EditorEvent::{Save, SaveAs, OverlayDirty}` несут `base_revision`, контроллер
отвергает stale; render work budget реализован в `vibe_render`
(`MAX_RENDER_WORK = 3_000_000_000`, `validate_work_budget`, ошибка через
`InvalidGeometry { field: "work_budget" }`); `EditorPrefs` по-прежнему не связаны с UI;
startup — `Store::open` non-destructive, destructive maintenance только после primary
guard; `save_preset` использует whole-directory build + swap с recovery. Windows
runtime по-прежнему не подтверждён.

Область: Rust Windows desktop app, редактор на `egui`, оверлей на Win32, изолированный
платформенный слой. Без интеграции с играми сверх разрешённого: только обычные API
Windows для собственного окна, без инъекций, чтения/записи памяти игры, перехвата
рендера, анализа кадров, работы с файлами игры, автоматизации ввода и обхода античита.
Глобальные горячие клавиши управляют только Vibe Aim.

---

## 1. Цели и не-цели

Цели первой версии:

- Статический оверлей-прицел поверх экрана: прозрачное окно, click-through, без захвата фокуса.
- Отдельный интерактивный редактор с предпросмотром 1:1 и с сеткой.
- Параметрические лучи, центральная точка, нарисованные PNG-лучи.
- Пресеты и настройки с версией формата, атомарным сохранением и защитой рабочих данных.
- Трей и глобальные горячие клавиши, единственный экземпляр процесса.
- Предпросмотр и оверлей используют **один и тот же** результат рендера.

Не-цели v1 (задел на будущее, не проектируем сейчас):

- Встроенный пиксельный редактор (кисть, ластик, отмена).
- Общая симметрия как явная команда.
- Ручное смещение прицела от центра монитора (в модели оставлено расширяемое место).
- Какие-либо игровые интеграции.

---

## 2. Принципы

1. **Однонаправленные зависимости.** Зависимости идут только «внутрь», к `vibe_core`.
   Никаких циклов. Направление обеспечивается отдельными workspace-крейтами, а не
   соглашением.
2. **`vibe_core` — чистый домен.** Ноль OS, UI, IO и времени. Только модель, геометрия,
   валидация, контракт изображения, типы схемы.
3. **Единственный рендерер.** Предпросмотр и оверлей получают байт-в-байт один буфер.
   Зум и пиксельная сетка — только представление, они не попадают в буфер.
4. **Физические пиксели — канон.** Модель хранит размеры в физических пикселях. Процесс
   объявляется **per-monitor DPI aware v2 до создания любых окон**, поэтому `rect_px`,
   `W/H` и координаты уже физические. DPI масштабирует интерфейс, но не толщину лучей.
5. **Платформа изолирована.** Win32 не знает модель, рендерер, редактор и хранилище.
   Он принимает готовый буфер и размещение, отдаёт события.
6. **Данные пользователя не теряются.** Любая запись атомарна; ошибка загрузки/импорта
   никогда не перезаписывает последнее рабочее состояние.
7. **Минимум зависимостей.** Каждая внешняя зависимость обоснована ниже; платформенные
   и контейнерные библиотеки не добавляются без нужды.

---

## 3. Структура workspace

```
vibe_aim/
├─ Cargo.toml                     # [workspace] + общие профили
├─ Cargo.lock                     # фиксирует точные версии
├─ ARCHITECTURE.md
├─ crates/
│  ├─ vibe_core/                  # домен: модель, геометрия, валидация, контракт рендера/схемы
│  │  └─ src/{lib.rs, ids.rs, units.rs, model.rs, geometry.rs, bounds.rs,
│  │           validate.rs, image.rs, settings.rs, monitor.rs, events.rs,
│  │           schema.rs, error.rs}
│  ├─ vibe_render/                # CPU-растеризация Preset -> AimImage; без IO и OS
│  │  └─ src/{lib.rs, bounds.rs, layers.rs, raster.rs, tests.rs}
│  ├─ vibe_store/                 # файлы: атомарная запись, версии схемы, PNG, бандлы
│  │  └─ src/{lib.rs, atomic.rs, bundle.rs, error.rs, json_io.rs, paths.rs,
│  │           png_io.rs, png_ops.rs, preset_io.rs, settings_io.rs, validate.rs,
│  │           version.rs}
│  ├─ vibe_platform_win/          # Win32: оверлей, трей, хоткеи, мониторы, single-instance
│  │  ├─ src/{lib.rs, platform.rs, overlay.rs, tray.rs, hotkeys.rs, dialogs.rs,
│  │  │        single_instance.rs, win32.rs}
│  │  └─ examples/overlay_probe.rs # ранний запуск: доказательство click-through/focus
│  ├─ vibe_editor/                # egui UI: список элементов, предпросмотр, свойства
│  │  └─ src/{lib.rs, app.rs, bridge.rs, state.rs, preview.rs, properties.rs,
│  │           elements.rs, presets.rs, toolbar.rs, dialogs.rs, hotkeys.rs, effects.rs}
│  └─ vibe_app/                   # composition root: бинарник + контроллер + проводка
│     └─ src/{main.rs, lib.rs, controller.rs, paths.rs, wiring.rs, app_event.rs,
│              placement.rs, preset_factory.rs}
└─ tests/
   └─ e2e/                        # сквозные тесты через фейки платформы/хранилища
```

Правило владения: общие файлы (`Cargo.toml` workspace, `Cargo.lock`, `tests/`) меняет
только интегратор. Каждый крейт имеет одного владельца (см. §8).

---

## 4. Граф зависимостей (одно направление)

```mermaid
graph TD
    core[vibe_core]
    render[vibe_render]
    store[vibe_store]
    platform[vibe_platform_win]
    editor[vibe_editor]
    app[vibe_app]

    render --> core
    store --> core
    platform --> core
    editor --> core
    editor --> render
    app --> core
    app --> render
    app --> store
    app --> platform
    app --> editor
```

- `vibe_core` не зависит ни от кого из workspace.
- `vibe_render`, `vibe_store`, `vibe_platform_win` зависят только от `vibe_core`.
- `vibe_editor` зависит от `vibe_core` и `vibe_render` (нужен предпросмотр), но **не**
  от платформы и **не** от хранилища.
- `vibe_app` — единственная точка, знающая все крейты. Только здесь создаётся `main`,
  разрешаются пути, запускаются потоки и связываются каналы.

Это делает невозможным, например, вызов Win32 из редактора или файловых операций из
рендерера — на уровне компиляции.

---

## 5. Контракты

### 5.1 Единицы, координаты, пиксельная сетка

Все размеры — **физические пиксели** (`f32` в модели для дробной геометрии, но
растеризация детерминирована). Процесс объявляется per-monitor DPI aware v2
(`SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`) **до
создания любых окон** и до инициализации eframe (см. §5.6, §5.8). Поэтому `rect_px`,
`W/H` и все координаты — уже физические device-пиксели и не зависят от масштаба
Windows (100/125/150/200%).

**Композиционное пространство (CS):**

- Непрерывные координаты, начало — геометрический центр выбранного монитора.
- `+X` вправо, `+Y` вниз.
- Единица = 1 физический пиксель.
- Угол `0°` — `+X`, положительные углы растут **по часовой стрелке**. В экранных
  координатах с `+Y` вниз точка на угле `θ` имеет направление `(cos θ, sin θ)`, что и
  даёт вращение по часовой стрелке.

**Пиксельная решётка и правило чётных/нечётных размеров (единое для оверлея и
предпросмотра):**

- Монитор занимает device-пиксели `[0,W) × [0,H)`; центр пикселя `(i,j)` в device-
  координатах — `(i + 0.5, j + 0.5)`.
- **Начало CS — геометрический центр прямоугольника монитора**:
  `O = monitor.min + (W/2, H/2)` (вещественные координаты). Для нечётного `W` (или `H`)
  `O` совпадает с центром центрального пикселя; для чётного — лежит на границе между
  двумя центральными пикселями. Это математическое определение, а не утверждение, что
  центр всегда попадает в целый device-пиксель.
- CS-координата центра пикселя буфера `(i,j)`:
  `cs(i,j) = origin_offset + (i + 0.5, j + 0.5)`, где `origin_offset: (f32, f32)` —
  CS-координата **левого верхнего угла** пикселя `(0,0)`. Рендерер выбирает
  `origin_offset` из границ содержимого и не зависит от `W/H`.
- Device-координата левого верхнего угла буфера:
  `monitor.min + (W/2 + origin_offset.x, H/2 + origin_offset.y)`. Окно оверлея ставится
  в **целый** device-пиксель `round(...)`.
- **Следствие для нечётных размеров.** При нечётном `W` (или `H`) и симметричном буфере
  величина `W/2 + origin_offset.x` может быть полуцелой; после `round` физическое
  размещение смещается на **до 0.5 px** относительно геометрического центра. Мы **не**
  утверждаем точную равную центровку на нечётных размерах: содержимое буфера точно в CS,
  а физическая позиция окна округлена. Сдвиг одинаков для предпросмотра 1:1 и оверлея,
  буфер не меняется.

Правило едино для чётных и нечётных размеров: один и тот же `AimImage` используется и
предпросмотром 1:1, и оверлеем; различается только округление физического размещения
(≤0.5 px). Пиксельная сетка предпросмотра рисуется поверх буфера в экранных координатах
редактора и в буфер не попадает.

**Правило центра:** центр CS всегда в геометрическом центре выбранного монитора.
При смене разрешения центр пересчитывается, при отключении монитора оверлей скрывается
до его возврата или выбора другого монитора.

### 5.2 Модель данных (`vibe_core`)

```rust
pub struct ElementId(pub u32);
pub struct AssetId(pub u32);
pub struct PresetId(pub String);   // стабильный ASCII-идентификатор (slug)

pub struct Vec2 { pub x: f32, pub y: f32 }
pub struct Rgba { pub r: u8, pub g: u8, pub b: u8, pub a: u8 } // straight sRGB

pub struct Stroke {
    pub color: Rgba,
    pub opacity: f32,            // 0..=1; эффективная альфа = color.a/255 * opacity
    pub thickness_px: f32,
}

pub struct Beam {
    pub length_px: f32,          // длина вдоль луча
    pub thickness_px: f32,       // толщина
    pub color: Rgba,
    pub opacity: f32,            // 0..=1; эффективная альфа заливки = color.a/255 * opacity
    pub stroke: Option<Stroke>,  // обводка снаружи
    pub angle_deg: f32,          // 0..360, 0=+X, по часовой
    pub distance_px: f32,        // центр -> середина внутреннего торца, без обводки
    pub rotation_deg: f32,       // доп. поворот вокруг точки привязки
    pub corner_radius_px: f32,   // 0..=min(length,thickness)/2
}

pub struct ImageBeam {
    pub asset: AssetId,
    pub size_px: Vec2,           // размер отрисовки по X/Y
    pub anchor_norm: Vec2,       // точка привязки на картинке, 0..1 по каждой оси
    pub position_px: Vec2,       // смещение точки привязки от центра CS
    pub rotation_deg: f32,       // поворот вокруг точки привязки
    pub opacity: f32,
}

pub enum ElementKind { Beam(Beam), ImageBeam(ImageBeam) }
pub struct Element { pub id: ElementId, pub visible: bool, pub kind: ElementKind }

pub enum CenterShape {
    Ellipse,
    RoundedRect { corner_radius_px: f32 },
}
pub struct CenterDot {
    pub visible: bool,
    pub shape: CenterShape,
    pub width_px: f32,
    pub height_px: f32,
    pub color: Rgba,
    pub opacity: f32,
    pub stroke: Option<Stroke>,
}

pub enum EdgeMode { AntiAliased, Crisp }

pub struct Preset {
    pub schema_version: u32,
    pub id: PresetId,
    pub name: String,
    pub center: CenterDot,
    pub elements: Vec<Element>,  // порядок отрисовки: index 0 = снизу
    pub edge_mode: EdgeMode,
}
```

**Геометрия луча (точный смысл):**

- Направление `d = (cos θ, sin θ)`, `θ = angle_deg`.
- Точка привязки (середина внутреннего торца):
  `A = distance_px * d` в CS.
- Луч — прямоугольник длины `length_px` и толщины `thickness_px`, идущий от `A` вдоль
  `d' = rotate(d, rotation_deg)`. Углы: `A ± (thickness/2)·perp(d')` и
  `A + length·d' ± (thickness/2)·perp(d')`.
- Обводка расширяет прямоугольник наружу на `stroke.thickness_px` (контур снаружи
  заливки), не меняя `distance_px` и `length_px`-семантику.
- Скругление углов — радиус внутри прямоугольника; `0` — прямые углы.

**Порядок отрисовки:** элементы рисуются в порядке `elements` (0 — первый/нижний).
Центральная точка в v1 рисуется **после** элементов (сверху). Это зафиксировано, чтобы
предпросмотр и оверлей совпадали.

**Композитинг и альфа обводки (M9):** внутри одного элемента сначала рисуется заливка
с альфой `color.a/255 * opacity`, затем обводка с альфой
`stroke.color.a/255 * stroke.opacity` (source-over поверх заливки). Обводка не
наследует `opacity` заливки и наоборот. Затем элемент композитится в буфер
source-over в sRGB (без линеаризации гаммы — задокументированное упрощение v1).
Итоговый буфер — **premultiplied RGBA8** (см. §5.3). Та же семантика альфы применяется
к `CenterDot` и его `stroke`.

**Клавиатура центрального объекта:** `width_px/height_px` независимы; `Ellipse` при
равных размерах даёт круг, при разных — овал; `RoundedRect` использует явный радиус.

### 5.3 Общий контракт рендера (`vibe_core::image`, реализация — `vibe_render`)

```rust
pub enum AlphaMode { Premultiplied }

pub struct AimImage {
    pub width: u32,
    pub height: u32,
    pub stride: u32,                 // байт на строку, = width*4
    pub pixels: Vec<u8>,             // RGBA8 premultiplied, строки сверху вниз
    pub alpha: AlphaMode,
    pub origin_offset: (f32, f32),   // CS-координата левого верхнего угла буфера, см. §5.1
}

pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,               // straight RGBA8
}
pub type SharedImage = Arc<DecodedImage>; // decode один раз, без копий на кадр

pub struct AssetCache { /* HashMap<AssetId, SharedImage> */ }
impl AssetCache { pub fn get(&self, id: AssetId) -> Option<SharedImage>; }

pub trait AssetProvider {
    fn image(&self, id: AssetId) -> Option<SharedImage>; // дешёвый Arc-клон
}

pub struct RenderOptions {
    pub supersample: u8,             // SxS сэмплов на пиксель, по умолчанию 4 (16 сэмплов)
}

pub fn render(
    preset: &Preset,
    options: &RenderOptions,
    assets: &dyn AssetProvider,
) -> Result<AimImage, RenderError>;

pub struct Bounds { pub min: Vec2, pub max: Vec2 } // в CS

pub fn render_bounds(
    preset: &Preset,
    assets: &dyn AssetProvider,
) -> Result<Bounds, RenderError>;

pub enum RenderError {
    TooLarge { width: u32, height: u32, bytes: u64 },
    MissingAsset(AssetId),
    InvalidGeometry { field: &'static str },
}
```

**Общие геометрические хелперы и лимиты (`vibe_core`, единый источник).** Геометрия и
проверка размеров живут в `vibe_core` как чистые функции; `vibe_render` их только
вызывает и **не** дублирует. Это гарантирует одинаковые `W/H`/`origin_offset` у
`render_bounds` и `render` и совпадение предпросмотра с оверлеем (G3).

```rust
// vibe_core::geometry — чистые функции, без IO/OS/времени.
pub struct CsRect { pub min: Vec2, pub max: Vec2 } // прямоугольник в CS

pub fn element_bounds(el: &Element) -> CsRect;      // видимый прямоугольник, вкл. обводку/поворот
pub fn center_bounds(c: &CenterDot) -> CsRect;      // вкл. обводку
pub fn preset_bounds(p: &Preset) -> Option<CsRect>; // union видимых; None = пустая композиция

pub struct AlignedBounds {
    pub rect: CsRect,
    pub origin_offset: (f32, f32), // CS-координата левого верхнего угла буфера
    pub width: u32,                // >= 1
    pub height: u32,               // >= 1
}
pub fn align_bounds(rect: CsRect) -> AlignedBounds; // +1 px, наружу до целых CS

// vibe_core::bounds — жёсткие лимиты (контракт, не пожелание).
pub const MAX_SIDE_PX: u32 = 16_384;
pub const MAX_BUFFER_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
pub const MAX_SUPERSAMPLE: u8 = 4;

pub fn checked_buffer_len(width: u32, height: u32) -> Result<usize, RenderError>;
// Существует, но renderer'ом не используется: заряжает фантомный intermediate
// buffer и не должна вызываться с реальным supersample.
pub fn validate_render_limits(width: u32, height: u32, supersample: u8)
    -> Result<(), RenderError>;

// Work budget сейчас реализован локально в vibe_render::bounds (crate-private):
// const MAX_RENDER_WORK: u64 = 3_000_000_000;
// fn validate_work_budget(width, height, supersample, layer_count)
//     -> Result<(), RenderError>;
// В vibe_core пока нет MAX_RENDER_WORK/check_render_work; вынос в core — follow-up.
```

- **Владение.** `vibe_core` владеет `geometry`/`bounds` и константами; `vibe_render`
  реализует только растеризацию и вызывает эти функции. Ни `render`, ни `render_bounds`
  не переопределяют геометрию/лимиты своими формулами. Исключение: work budget
  (`MAX_RENDER_WORK`/`validate_work_budget`) сейчас локально в `vibe_render::bounds`;
  вынос в core — follow-up (G9).
- **Путь `render_bounds`:** `preset_bounds` → `align_bounds` → `checked_buffer_len`
  (итоговый буфер). **Путь `render`:** те же `align_bounds` и `checked_buffer_len` до
  аллокации **единственного итогового** буфера; `supersample` проверяется отдельно
  (`1..=MAX_SUPERSAMPLE`), затем `prepare_layers` и `validate_work_budget` до
  `allocate_buffer`/`rasterize`. Промежуточный supersampled-буфер **не выделяется**:
  сэмплы вычисляются в цикле по пикселю (см. «Реализация supersample» ниже). Поэтому
  размеры и `origin_offset` у обоих путей идентичны.

Правила контракта:

- Рендерер **чистый и детерминированный**: одинаковый вход → одинаковые байты, без
  OS/IO/времени/случайности.
- `render` всегда работает в масштабе 1:1 физических пикселей. **Зум и сетка не входят
  в рендер** — предпросмотр только масштабирует готовый буфер (nearest-neighbor).
- `EdgeMode::Crisp` превращает покрытие в 0/1 порогом `>= 0.5`; `AntiAliased`
  использует покрытие от суперсэмплинга.
- Обводка и заливка композитируются в straight-альфе, затем весь буфер переводится в
  premultiplied один раз в конце.
- `AimImage` — единственный формат передачи и оверлею, и предпросмотру. Это гарантирует
  совпадение «1:1» по построению.
- `AssetProvider` — шов: рендерер не читает файлы; PNG декодирует хранилище.
  `AssetCache` хранит `Arc<DecodedImage>`; редактор и рендерер получают дешёвый
  `Arc`-клон, декодирование не повторяется на кадр (см. §5.7).

**Границы рендера (render bounds) и пустая композиция (B4):**

- `render_bounds` = объединение CS-прямоугольников всех **видимых** элементов (включая
  обводку) и центральной точки, если она видима, расширенное на 1 px (сглаживание) и
  выровненное наружу до целых CS-координат.
- Если нет ни одного видимого элемента и центр скрыт, композиция **допустима**: буфер
  `1×1` полностью прозрачен (`rgba = [0,0,0,0]`), `origin_offset = (-0.5,-0.5)` (центр
  единственного пикселя совпадает с началом CS). Пустая композиция — не ошибка.
- Пресет с `elements.len() == 0` валиден (см. §5.5); `StartMode::Empty` создаёт его.
- `render` возвращает `AimImage` с `width/height`, равными целым размерам выровненного
  прямоугольника (минимум `1×1`); `render_bounds` и `render` используют одну и ту же
  функцию границ.

**Реализация supersample (фактическая):**

- `vibe_render::raster::rasterize` для каждого целевого пикселя выполняет вложенные циклы
  `S×S` (`S = supersample`), накапливает coverage и композитит слои. Промежуточный
  буфер `(W*S)×(H*S)` **не создаётся**.
- Поэтому лимит промежуточного буфера к рендеру не применяется. Ограничивать нужно
  **итоговый** буфер и **объём работы** (число сэмплов), иначе большой `W*H` при `S=4`
  может надолго занять UI-поток без превышения лимита байт.
- Предпросмотр и оверлей вызывают `vibe_render::render` с одним и тем же
  `RenderOptions::default()` (`supersample = 4`); отдельного preview-only override нет.

**Жёсткие лимиты до выделения памяти (M1) — текущее состояние:**

- `checked_buffer_len(width, height)` — реальная проверка итогового буфера перед
  аллокацией: `width/height != 0`, `width <= MAX_SIDE_PX` (16384), `height <= MAX_SIDE_PX`,
  `width*height*4 <= MAX_BUFFER_BYTES` (256 MiB), всё через `checked_*`.
- `validate_supersample(s)` — диапазон `1..=MAX_SUPERSAMPLE` (1..=4).
- `validate_render_limits(w, h, s)` в `vibe_core::image` **сейчас не используется**
  рендерером и дополнительно «заряжает» фантомный промежуточный буфер
  `(w*s)*(h*s)*4`; для `4096×4096` при `s=4` это 1 GiB и ложный отказ, хотя реальный
  итоговый буфер — 64 MiB. Эту функцию нужно либо привести к проверке только итогового
  буфера, либо удалить/переопределить контракт (required API change).
- Все умножения/сложения — `checked_mul`/`checked_add`; переполнение или превышение
  любого лимита → `RenderError::TooLarge { width, height, bytes }`. Ни один путь не
  аллоцирует по данным пользователя без этой проверки.

**Work/samples budget (реализовано в `vibe_render`):**

- Бюджет работы проверяется **до** аллокации и растеризации:
  `work = width * height * supersample^2 * layer_count`, где `layer_count` — число
  подготовленных слоёв из `prepare_layers` (центр + видимые элементы, включая отдельные
  проходы заливки/обводки). Все умножения checked; переполнение отвергается.
- Реализация локальна в `vibe_render::bounds` (crate-private), а не в `vibe_core`:
  `MAX_RENDER_WORK = 3_000_000_000` и `validate_work_budget(width, height, supersample,
  layer_count)`. `render` вызывает её после `prepare_layers`, до `allocate_buffer` и
  `rasterize`; `render_bounds` бюджет не проверяет (слоёв не готовит).
- Порог проверен unit-тестами: `4096×4096` при `4×` с 8 подготовленными слоями
  (`2^31 = 2 147 483 648`) допускается, а `16384×16384` при `4×` даже с 1 слоем
  (`2^32 = 4 294 967 296`) отвергается. Композиция `5002×5002` при `4×` с 8 слоями
  отвергается до аллокации/растеризации.
- **Ошибка:** `RenderError` пока не имеет отдельного варианта; превышение бюджета
  возвращается как `RenderError::InvalidGeometry { field: "work_budget" }` и доходит до
  UI/статуса, не роняя контроллер. Выделенный вариант (`WorkBudgetExceeded { .. }`) —
  follow-up, требующий правки `vibe_core::image`.
- Вынос `MAX_RENDER_WORK`/`validate_work_budget` в `vibe_core` — follow-up, не
  обязательный для текущего поведения. Gate `G-RENDER-BUDGET` (§9).

**Ошибки и ссылочная целостность ассетов (M10).** `vibe_core::validate` проверяет только
синтаксис/диапазоны полей `ImageBeam` (`size_px`, `anchor_norm`, `opacity`, `rotation_deg`)
и **не** может проверить существование `AssetId` — у core нет списка ассетов. Существование
`AssetId` проверяется там, где доступен набор ассетов: `render`/`render_bounds` через
`AssetProvider` → `RenderError::MissingAsset(AssetId)`; `vibe_store` при сохранении/
загрузке пресета; контроллер при импорте/замене PNG. Ни один слой не паникует на
отсутствующем ассете.

### 5.4 Контракт хранилища (`vibe_store`)

Хранилище не знает про Windows: корневой каталог **инжектируется**. `vibe_app`
разрешает путь (см. §5.8) и передаёт его. Это делает хранилище тестируемым на временном
каталоге.

```rust
pub struct Store { root: PathBuf }

impl Store {
    pub fn open(root: PathBuf) -> Result<Store, StoreError>; // создаёт layout, НЕ удаляет

    /// Destructive maintenance; вызывается только после primary guard.
    pub fn cleanup_after_startup(&self) -> Result<(), StoreError>;

    pub fn load_settings(&self) -> Result<AppSettings, LoadError>;      // нет файла -> default
    pub fn save_settings(&self, s: &AppSettings) -> Result<(), SaveError>;

    pub fn list_presets(&self) -> Result<Vec<PresetSummary>, StoreError>;
    pub fn load_preset(&self, id: &PresetId) -> Result<LoadedPreset, LoadError>;
    pub fn allocate_preset_id(&self, name: &str) -> Result<PresetId, StoreError>; // unique slug
    pub fn save_preset(&self, p: &Preset) -> Result<(), SaveError>; // merge staging for p.id
    pub fn save_preset_as(&self, p: &Preset, new_name: &str) -> Result<PresetId, SaveError>;
    pub fn rename_preset(&self, id: &PresetId, new_name: &str) -> Result<(), SaveError>;
    pub fn delete_preset(&self, id: &PresetId) -> Result<(), StoreError>;
    pub fn duplicate_preset(&self, id: &PresetId, new_name: &str) -> Result<PresetId, StoreError>;

    // PNG-ассеты текущего (в т.ч. ещё не сохранённого) черновика. Draft получает
    // PresetId при создании; ассеты пишутся в staging и коммитятся при save.
    pub fn import_png_from_path(&self, id: &PresetId, src: &Path)
        -> Result<(AssetId, SharedImage), ImportError>; // путь валидируется здесь
    pub fn replace_png_from_path(&self, id: &PresetId, asset: AssetId, src: &Path)
        -> Result<SharedImage, ImportError>;
    // байтовые варианты — для тестов/встроенных данных, без пути
    pub fn import_png(&self, id: &PresetId, bytes: &[u8])
        -> Result<(AssetId, SharedImage), ImportError>;
    pub fn replace_png(&self, id: &PresetId, asset: AssetId, bytes: &[u8])
        -> Result<SharedImage, ImportError>;
    pub fn discard_draft(&self, id: &PresetId) -> Result<(), StoreError>; // удалить staging

    // Экспорт работает и для несохранённого черновика: Preset + его ассеты.
    pub fn export_preset(&self, preset: &Preset, assets: &AssetCache, dest: &Path)
        -> Result<(), ExportError>;
    pub fn import_preset(&self, src: &Path) -> Result<PresetId, ImportError>;
}
```

**`AppSettings` (полная схема, M8) — в `vibe_core::settings`, хранится в
`settings.json`:**

```rust
pub struct Hotkey {
    pub modifiers: HotkeyModifiers, // Ctrl | Alt | Shift | Win
    pub vk: u32,                    // виртуальный код клавиши (RegisterHotKey)
}
pub struct HotkeyConfig {
    pub open_editor: Hotkey,        // по умолчанию, напр. Ctrl+Alt+E
    pub toggle_overlay: Hotkey,     // по умолчанию, напр. Ctrl+Alt+H
}

pub struct AppSettings {
    pub schema_version: u32,
    pub last_preset: Option<PresetId>,
    pub selected_monitor: Option<MonitorId>,              // стабильный ключ, см. §5.6/§11
    pub selected_monitor_rect: Option<(i32, i32, i32, i32)>, // fallback-эвристика
    pub overlay_visible: bool,
    pub hotkeys: HotkeyConfig,                            // B2: настраиваемые горячие клавиши
    pub editor: EditorPrefs,
}

pub struct EditorPrefs { pub zoom: f32, pub show_grid: bool, pub show_center_guides: bool }
```

- `load_settings` без файла → `AppSettings::default()`; битый/несовместимый файл →
  ошибка, работа на `default`, файл **не перезаписывается** до успешного сохранения.
- Хоткеи меняются через `EditorEffect::SetHotkeys`; при неудаче `RegisterHotKey`
  контроллер сохраняет прежнее рабочее сочетание в `AppSettings` и сообщает причину
  (B2). `settings.json` пишется тем же однофайловым atomic path (tmp + sync + rename).
- `EditorPrefs` (zoom/grid/guides) сериализуются и валидируются, но **сейчас не связаны
  с UI**: `UiState` ставит свои значения, изменения не сохраняются. Требуется проводка
  или явная пометка reserved; gate `G-PREFS` (§5.7, §9).
- `MonitorId` — нормализованный `device_name` (session-stable), см. §5.6/§11; `rect_px`
  хранится отдельно (`selected_monitor_rect`) и используется как fallback.

**Раскладка на диске** (под `root`):

```
settings.json
presets/<preset_id>/preset.json
presets/<preset_id>/preset.json.bak          # best-effort, НЕ журнал восстановления
presets/<preset_id>/assets/<asset_id>.png
presets/.new-<preset_id>/                    # in-progress replacement dir (save_preset)
presets/.old-<preset_id>/                    # previous dir moved aside by the swap
drafts/<preset_id>/assets/<asset_id>.png     # staging несохранённого черновика
```

`.new-<id>` и `.old-<id>` — служебные каталоги directory swap, а не пресеты:
`list_presets`/`count_presets` пропускают имена, не являющиеся safe slug.

**Схема и версии:**

- Каждый JSON-документ содержит `schema_version: u32` и общий `CURRENT_SCHEMA_VERSION`.
- `version == CURRENT` → читать как есть.
- `version < CURRENT` → последовательные миграции `v0→v1→…`, результат валидируется.
- `version > CURRENT` → `UnsupportedVersion`; файл **не трогаем**, работаем на
  последнем рабочем состоянии.
- Валидация после десериализации (см. §5.5). Невалидный файл = ошибка, а не паника.

**Атомарность записи (фактическая реализация и её границы):**

`vibe_store::atomic` атомарен для **одного файла**:

1. Сериализовать в память и провалидировать round-trip.
2. Записать sibling `.tmp-*` в том же каталоге (переименование в пределах тома).
3. `flush` + `sync_all` временного файла.
4. `std::fs::rename(tmp, dest)` (на Windows заменяет существующий файл; проверка на
   целевом toolchain остаётся gate).
5. Для `preset.json` — best-effort копия `<dest>.bak` перед rename; `.bak` не читается
   при старте и не является журналом восстановления. `save_settings` пишет без `.bak`.

`save_preset` **не мутирует живой каталог**: он собирает полный replacement-каталог
`presets/.new-<id>` и затем меняет каталоги местами:

1. `build_preset_dir`: создать `.new-<id>/assets`, hard-link (или durable copy)
   существующие asset-файлы, поверх записать pending-байты из `drafts/<id>/assets/`,
   проверить наличие каждого referenced asset, сохранить старый `preset.json` как
   `.new-<id>/preset.json.bak`, затем атомарно записать новый `preset.json`.
   Предварительно `save_preset` завершает возможный прерванный swap для этого id.
2. `swap_in_preset`: удалить stale `.old-<id>`. Если живой `presets/<id>` есть:
   `rename(<id> → .old-<id>)`, затем `rename(.new-<id> → <id>)`, затем удалить
   `.old-<id>` (best effort). Если живого каталога нет — сразу
   `rename(.new-<id> → <id>)`.
3. Если rename нового каталога не удался при существовавшем живом каталоге — вернуть
   `.old-<id>` на место `presets/<id>` и удалить `.new-<id>`; живой пресет остаётся
   прежним.

**Что гарантируется:** каждый живой каталог `presets/<id>` — это цельный каталог
(старый или новый), а не смесь assets одного сохранения с `preset.json` другого.
Аварийное завершение между двумя rename оставляет `.old-<id>`, и следующий startup
восстанавливает предыдущий каталог. Ошибка в живом процессе не трогает живой каталог.

**Что НЕ гарантируется (честно):**

- Пара rename не атомарна как единая операция. Crash между ними не теряет данные
  благодаря `.old-<id>`, но восстановление происходит только на следующем
  `cleanup_after_startup`, а не в момент crash.
- Создание **нового** пресета (`save_preset_as`, `duplicate_preset`, `import_preset`)
  пишет напрямую в `presets/<new_id>` и при ошибке удаляет каталог best-effort. Crash
  посреди такой записи может оставить частично созданный финальный каталог; startup
  recovery обрабатывает только `.new-<id>`/`.old-<id>`, а не неполный финальный
  каталог.
- Нет fsync родительского каталога после rename; `sync_all` синхронизирует файл, но
  долговечность самой записи каталога на Windows не гарантируется.
- `.bak` не восстанавливается автоматически; recovery использует `.old-<id>`, а не
  `.bak`.
- `load_preset` проверяет наличие/декодирование каждого referenced asset и возвращает
  `MissingAsset`/`InvalidData`; он не «лечит» и не удаляет пресет.

**Startup recovery (текущее состояние):**

- `Store::open` **non-destructive**: создаёт (если нужно) `root`, `presets/` и `drafts/`,
  но не удаляет `.tmp-*`, drafts или артефакты прерванного save. Это позволяет второму
  экземпляру открыть store, не задев файлы primary.
- `Store::cleanup_after_startup` выполняет destructive maintenance и вызывается
  приложением только после подтверждения primary (single-instance guard):
  `recover_pending_swaps` → `cleanup_orphan_drafts` → `cleanup_temp_files`.
- Восстановление swap для каждого id:
  - `.old-<id>` есть и живой `presets/<id>` есть → swap завершён, `.old-<id>` удаляется;
  - `.old-<id>` есть, живого каталога нет → swap прерван до установки нового каталога,
    `.old-<id>` возвращается как `presets/<id>` (откат к предыдущему рабочему пресету);
  - `.new-<id>` всегда удаляется (незавершённая сборка; живой каталог авторитетен).
- Orphan draft — каталог `drafts/<id>`, для которого нет `presets/<id>`; он недостижим
  для сохранённых пресетов и удаляется. Draft сохранённого пресета сохраняется.
- `.tmp-*` удаляются с ограничением глубины (≤8) и без перехода по symlink.
- В репозитории есть unit-тесты recovery (`open_is_non_destructive_for_a_second_instance`,
  `recovery_rolls_back_interrupted_swap`, `recovery_keeps_committed_swap`,
  `recovery_discards_abandoned_new_dir`), но в этом обновлении документа они **не
  запускались**; Windows runtime — pending.

**Остаточные gap'ы до полного заявления crash-consistency:**

- Fault-injection тесты для каждого шага swap (crash после build, после первого rename,
  после второго rename) и старт после crash на Windows. Текущие unit-тесты
  симулируют состояния на диске, но не полный набор crash-точек.
- Защита создания нового пресета: писать через `.new-<new_id>` + swap или удалять
  неполные финальные каталоги на startup.
- fsync родительского каталога после rename и проверка семантики `std::fs::rename`
  на целевом Windows toolchain.
- Статус: **реализован directory swap + recovery; fault-injection/Windows — pending**;
  gate `G-STORE-CRASH` (§9).

**Ошибки сохранения:** при ошибке в живом процессе живой каталог пресета остаётся
прежним (directory swap откатывается или не начинается); приложение сообщает причину.
Для crash между двумя rename это утверждение обеспечивается recovery на следующем
startup; для частично созданного нового пресета и для durability каталога — нет
(см. gap'ы выше).

**Save / SaveAs / Rename / staging merge (F5):**

- `NewPreset(StartMode)`: контроллер вызывает `allocate_preset_id(name)` (имя по умолчанию,
  напр. `Untitled`) → уникальный slug `PresetId`; Draft получает id, staging —
  `drafts/<id>/assets/`.
- `Save(p)`: собрать полный replacement-каталог `presets/.new-<id>`: hard-link/copy
  существующие assets, поверх — pending assets из `drafts/<id>/assets/`, проверить
  referenced assets, записать `preset.json`; затем directory swap
  (`<id>` → `.old-<id>`, `.new-<id>` → `<id>`, удалить `.old-<id>`). Живой каталог не
  мутируется до swap. Отсутствующий referenced asset → `SaveError::MissingAsset`.
  После успеха staging удаляется best-effort. **Ограничение:** каждый живой каталог
  целен, но пара rename не атомарна; crash между ними восстанавливается на следующем
  startup (см. «Атомарность записи» выше, G8).
- `SaveAs(p, new_name)`: **новый** `PresetId` через `allocate_preset_id`; старый пресет не
  трогается. Все referenced assets копируются из staging/текущего пресета в
  `presets/<new_id>/assets/`, затем пишется `preset.json` с новым id/name. При ошибке
  каталог нового пресета удаляется (best-effort). **Ограничение:** это прямая запись в
  финальный каталог, не directory swap; crash может оставить частично созданный новый
  пресет (см. «Остаточные gap'ы» выше).
- `RenamePreset(id, new_name)`: меняется **только** `Preset.name`; `PresetId` (slug)
  неизменен, файлы не перемещаются.
- `ImportPreset(src)`: новый `PresetId` через `allocate_preset_id`; коллизия — суффикс;
  исходный бандл не меняется.
- `duplicate_preset(id, new_name)`: новый `PresetId`; копирует `preset.json` и все assets
  из `presets/<id>/assets/` в `presets/<new_id>/assets/`; исходный пресет не меняется.
- **Collision:** slug-коллизия разрешается детерминированным суффиксом `-2`, `-3`, … до
  лимита, иначе `SaveError::PresetIdExhausted`. Имена (`name`) могут совпадать — id
  уникален. `AssetId` выделяется уникально; повторная запись того же id — атомарная замена.

**PNG-импорт:**

- Путь (`*_from_path`) валидируется в `vibe_store`: существует, обычный файл,
  канонизирован, PNG по расширению/магии, лимиты; иначе `ImportError` без записи.
- Сначала проверка заголовка и лимитов (размеры, байты) **до** полного декодирования.
- Декодирование в straight RGBA8; повреждённый/слишком большой PNG → `ImportError`
  с причиной. Результат кэшируется как `Arc<DecodedImage>`.
- Копия PNG сохраняется в `drafts/<preset_id>/assets/` (несохранённый черновик) или
  `presets/<preset_id>/assets/`, поэтому исходник можно удалить; `save_preset`
  коммитит staging в `presets/`, `discard_draft` удаляет staging.
- Замена картинки сохраняет `asset`-id, `size_px`, `anchor_norm`, `position_px`,
  `rotation_deg`: store меняет только файл/байты, модель элемента не трогается.
- Импорт PNG-ассета ≠ импорт пресета-бандла: ассет добавляется в текущий черновик,
  бандл создаёт новый пресет (`import_preset`).

**Экспорт/импорт:** самодостаточный бандл, содержащий манифест пресета и все PNG.

- Пути `src`/`dest` приходят из `FilePicked` (controller) и валидируются в `vibe_store`
  (канонизация, существование/родитель, лимиты); ошибка → `ImportError`/`ExportError`
  без частичной записи.
- **Реализованный формат:** один файл с magic `VAIM`, `u16 format_version`,
  `u32 manifest_len`, JSON-манифест, затем секции `[u32 asset_id][u32 len][bytes]`.
  Без внешних зависимостей; лимиты проверяются при чтении (manifest ≤4 MiB, asset ≤8 MiB,
  total ≤1 GiB, ≤4096 assets).
- **Импорт также принимает каталог** (`manifest.json`/`preset.json` + `assets/`) для
  устойчивости; manifest id не доверяется, новый `PresetId` выделяется заново.
  Экспорт всегда пишет один файл-контейнер.

**Пути:** `vibe_store` принимает готовый `root`. Разрешение пути — в `vibe_app`
(`%APPDATA%\VibeAim` через переменную окружения/known folder; без крейта `directories`).

### 5.5 Валидация (общая, в `vibe_core::validate`)

Возвращает `Result<(), ValidationError { field, reason }>`; используется и редактором
(живая подсветка), и хранилищем (перед записью), и импортом.

| Поле | Ограничение |
|---|---|
| `length_px` | `0..=4096` |
| `thickness_px` | `1..=512` |
| `distance_px` | `0..=8192` |
| `angle_deg` | нормализуется в `[0,360)` |
| `rotation_deg` | нормализуется в `(-180,180]` |
| `corner_radius_px` (луч) | `0..=min(length,thickness)/2` |
| `opacity` | `0..=1` |
| `stroke.thickness_px` | `0..=64` |
| центр `width_px/height_px` | `0..=1024` |
| `corner_radius_px` (прямоугольник) | `0..=min(width,height)/2` |
| `elements.len()` | `0..=256` (пустая композиция допустима, B4) |
| `Stroke.opacity` | `0..=1` |
| `ImageBeam.size_px` | каждая ось `1..=4096` |
| `ImageBeam.anchor_norm` | `0..=1` по каждой оси |
| `ImageBeam.opacity` | `0..=1` |
| `ImageBeam.asset` | диапазон `AssetId`; **существование** проверяется не core, а render/store/controller (§5.3) |
| буфер рендера | сторона `<= 16384`, байты `<= 256 MiB` (проверка до аллокации, M1) |
| работа рендера (render-time, не `validate_preset`) | `width*height*supersample^2*layer_count <= MAX_RENDER_WORK` (3e9; `validate_work_budget` в `vibe_render`), проверка до аллокации/растеризации (G9) |
| `Hotkey.vk` | допустимый VK, совместимый с `RegisterHotKey`; иначе ошибка |
| `name` | непустой, `1..=64` символов |
| PNG стороны | `1..=4096` каждая |
| PNG байты | `<= 8 MiB` |
| декодированный RGBA | `<= 64 MiB` |
| число пресетов | `<= 512` |

Валидация **не паникует** на пользовательских данных; все нарушения — типизированные
ошибки.

`vibe_core::validate` не видит набор ассетов и проверяет только поля/диапазоны. Ссылочная
целостность (`AssetId` существует) — на границе с ассетами: `render`/`render_bounds`
(`AssetProvider`), `vibe_store` при save/load, контроллер при импорте/замене PNG.

### 5.6 Win32-оверлей: обязанности (`vibe_platform_win`)

Платформа ничего не знает о модели и рендере. Она получает `AimImage` и размещение,
отдаёт события. `MonitorInfo`/`MonitorId` живут в `vibe_core` (общие с редактором —
B1), платформа их только заполняет.

```rust
// в vibe_core::monitor — общий тип, чтобы редактор не зависел от платформы (B1).
// v1: MonitorId = нормализованный device_name (session-stable). rect хранится отдельно
// в MonitorInfo.rect_px и AppSettings.selected_monitor_rect; device path/EDID отложен (§11).
pub struct MonitorId(pub String);
pub struct MonitorInfo {
    pub id: MonitorId,
    pub device_name: String,           // для отображения и fallback, см. §11
    pub rect_px: (i32, i32, i32, i32), // left, top, right, bottom (физические px)
    pub dpi: u32,
    pub primary: bool,
}

pub struct PlatformConfig {
    pub hotkeys: HotkeyConfig,               // B2
    pub initial_monitor: Option<MonitorId>,  // B1
}

pub enum HotkeySlot { OpenEditor, ToggleOverlay } // vibe_core::events::HotkeySlot
pub enum PngIntent { Add, Replace(ElementId) }    // vibe_core::events::PngIntent
pub enum FileDialogRequest {                      // vibe_core::events
    OpenPng(PngIntent),  // GetOpenFileNameW
    OpenBundle,          // GetOpenFileNameW
    SaveBundle,          // GetSaveFileNameW
}

pub enum OverlayCommand {
    Show { image: AimImage, top_left_px: (i32, i32) },
    Update { image: AimImage, top_left_px: (i32, i32) },
    Hide,
}

pub enum PlatformCommand {
    Overlay(OverlayCommand),
    SetHotkeys(HotkeyConfig),   // B2: перерегистрация сочетаний
    PickFile { request: FileDialogRequest }, // generic open/save на platform thread
    Shutdown,                   // B7: остановить message loop и потоки
}

// vibe_core::events::PlatformEvent (re-export); платформа только конструирует.
pub enum PlatformEvent {
    HotkeyOpenEditor,
    HotkeyToggleOverlay,
    TrayOpenEditor,
    TrayToggleOverlay,
    TrayQuit,
    DisplaysChanged(Vec<MonitorInfo>),
    MonitorLost(MonitorId),
    SecondInstanceLaunched,     // M4
    FilePicked { path: Option<PathBuf>, request: FileDialogRequest }, // None = отмена
    HotkeyConflict { slot: HotkeySlot, reason: String },
    Error(PlatformError),
}

pub trait Platform {
    // Platform сам шлёт AppEvent::Platform(..) в общий канал; второго Receiver нет (M-2).
    fn start(cfg: PlatformConfig, events: Sender<AppEvent>)
        -> Result<PlatformHandle, PlatformError>;
}
pub struct PlatformHandle {
    pub commands: Sender<PlatformCommand>,
    pub wake: WakeHandle,           // M3: будит Win32 message loop после send
    thread: JoinHandle<()>,         // владелец join handle платформенного потока
    done: Receiver<()>,             // completion: поток сигналит о выходе
    shutdown_requested: AtomicBool, // идемпотентность request_shutdown
}
impl PlatformHandle {
    // Только Platform::start: commands + wake + thread + done-receiver.
    pub fn new(commands: Sender<PlatformCommand>, wake: WakeHandle,
               thread: JoinHandle<()>, done: Receiver<()>) -> Self;
    // Идемпотентно: первый вызов send(Shutdown)+wake, повторный — no-op.
    pub fn request_shutdown(&self);
    // Polling-предикат (не блокирует), альтернатива таймауту.
    pub fn is_finished(&self) -> bool;
    // Потребляет handle. Ждёт completion через done.recv_timeout(timeout);
    // фактический thread.join() — только после сигнала. См. ниже.
    pub fn join(self, timeout: Duration) -> Result<(), PlatformJoinError>;
}
pub struct WakeHandle { /* HWND message-only окна */ }
impl WakeHandle { pub fn wake(&self); }
pub enum PlatformJoinError { Timeout, Poisoned }
```

**Жизненный цикл `PlatformHandle` (B7).**

- `Platform::start` — единственный создатель `PlatformHandle`; поток платформы стартует
  внутри `start`. Handle — единственный владелец `thread`/`done`; `commands`/`wake` можно
  клонировать для отправки, но shutdown/join инициирует только владелец handle
  (`vibe_app`/контроллер).
- Поток платформы завершается **только** после `PlatformCommand::Shutdown`:
  `PostQuitMessage`, удаление трея/оверлея, освобождение mutex/event, затем сигнал
  completion (`done.send(())` или drop sender) и выход.
- `request_shutdown()` = первый `send(Shutdown)` + `wake()`; повторный вызов — no-op
  (`AtomicBool`/`swap`). Ошибка `send` (поток уже вышел) — не паника.
- **Timed join без блокирующего `std::thread::join`.** У `JoinHandle` нет таймаута,
  поэтому `join(timeout)` не вызывает его «с таймаутом». Механизм:
  1. `done.recv_timeout(timeout)` — ждём completion-сигнал от потока.
  2. `Ok(())`/`Disconnected` → поток завершился; только теперь `thread.join()`
     (немедленный) и `Ok(())`; `Err` из `thread.join()` (паника) → `Poisoned`.
  3. `Err(Timeout)` → `Err(PlatformJoinError::Timeout)`, handle потреблён, поток может
     ещё жить; вызывающий делает fallback (§5.8: cleanup + `std::process::exit(0)`).
  Polling-альтернатива: цикл `is_finished()` с дедлайном, затем `thread.join()`.
- Handle живёт весь процесс; `Drop` не убивает поток молча. Контроллер обязан вызвать
  `request_shutdown()` + `join(timeout)` на `QuitRequested`.

**Единый канал событий (M-2).** `AppEvent`/`PlatformEvent`/`EditorEvent` определены в
`vibe_core::events` (plain data, без OS/UI; в core, чтобы platform/editor/app не
образовывали цикл); `PlatformError` — тоже plain data
(`code: u32`, `message: String`). Платформа получает `Sender<AppEvent>` и шлёт
`AppEvent::Platform(..)`; она **не** возвращает свой `Receiver` и не создаёт второй
канал. Контроллер владеет единственным `Receiver<AppEvent>` (§5.8).

**MonitorId v1 (M-6, F4).** `MonitorId` = нормализованный `device_name` (стабилен в
пределах сессии). `rect_px` — отдельное поле `MonitorInfo`/`AppSettings.selected_monitor_rect`,
не часть идентификатора. Изменение `rect_px`/DPI у существующего монитора →
`DisplaysChanged` (контроллер пересчитывает размещение); `MonitorLost` — только когда
монитор исчез. Устойчивый device path/EDID отложен (dependency budget, §11); риск смены
`\\.\DISPLAYn` сохраняется.

**Пробуждение message loop (M3).** Поток платформы блокируется в
`GetMessage`/`MsgWaitForMultipleObjects` и не увидит `mpsc`-канал сам по себе. Поэтому:

- Платформа создаёт message-only окно (`CreateWindowEx` с `HWND_MESSAGE`).
- `WakeHandle::wake` делает `PostMessage(hwnd, WM_APP_WAKE, 0, 0)`; на `WM_APP_WAKE`
  цикл неблокирующе (`try_recv`) вычитывает `PlatformCommand` и обрабатывает.
- Контроллер всегда вызывает `wake()` после отправки команды (включая `Shutdown`).
- Альтернатива — `MsgWaitForMultipleObjects` на event-handle; выбор — spike (§11).

Message-only окно используется **только** для wake. Broadcast-сообщения
`WM_DISPLAYCHANGE`/`WM_SETTINGCHANGE` message-only окна не получают: их принимает
top-level окно оверлея (или отдельное скрытое top-level окно платформы), а
`WM_DPICHANGED` приходит в конкретное окно. Это деталь Win32, подтверждается spike (§11).

Обязанности платформенного потока (свой Win32 message loop):

- **DPI (B6).** `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`
  вызывается в `vibe_app::main` **до** любых окон и до eframe; платформа проверяет, что
  awareness уже выставлен, и не понижает его. `MonitorInfo.rect_px` и `dpi` — из
  `GetMonitorInfo`/`GetDpiForMonitor`, уже в физических пикселях.
- **Оверлей.** Создать layered, topmost, no-activate, tool-окно с прозрачностью и
  пропуском кликов. Ожидаемые расширенные стили: `WS_EX_LAYERED`, `WS_EX_TRANSPARENT`,
  `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, `WS_EX_TOPMOST`. Пиксельная прозрачность —
  через layered-поверхность (`UpdateLayeredWindow`); RGBA8 premultiplied из `AimImage`
  конвертируется в порядок байт, ожидаемый layered API (вероятно BGRA — **проверить**).
  Окно не активируется и не забирает фокус.
- **Размер окна.** Окно = размер буфера, позиционируется по `top_left_px` (целый
  device-пиксель, см. §5.1). Это уменьшает память/обновления по сравнению с
  полноэкранным буфером. При изменении пресета окно пересоздаётся/переразмеривается.
- **Перерисовка по требованию.** Нет постоянного цикла: обновление только по
  `OverlayCommand::Update` и по системным событиям (`WM_DISPLAYCHANGE`,
  `WM_SETTINGCHANGE`, `WM_DPICHANGED`, потеря монитора). Скрытый оверлей не рендерится.
- **Мониторы (F4).** Перечисление мониторов. Broadcast `WM_DISPLAYCHANGE`/
  `WM_SETTINGCHANGE` принимает top-level окно (оверлей или скрытое top-level окно
  платформы), **не** message-only окно. `DisplaysChanged` — при изменении набора/`rect_px`/
  DPI (контроллер пересчитывает размещение); `MonitorLost` — **только** при исчезновении
  монитора. `MonitorLost` несёт `MonitorId`. Центр и размещение считает `vibe_app`, не
  платформа.
- **Трей.** `Shell_NotifyIcon` + контекстное меню (открыть редактор, показать/скрыть,
  выход). Трей — запасной путь управления.
- **File dialogs (F1).** По `PlatformCommand::PickFile { request }` платформа показывает
  модальный диалог на **своём** потоке с owner — top-level HWND (оверлей или скрытое
  top-level окно): `GetOpenFileNameW` для `OpenPng`/`OpenBundle`, `GetSaveFileNameW` для
  `SaveBundle` (feature `Win32_UI_Controls_Dialogs`). Контроллер не блокируется:
  результат — `PlatformEvent::FilePicked { path, request }` (`None` = отмена). Платформа
  только выбирает путь; валидированный import/export делает `vibe_store`. Пока диалог
  открыт, platform thread занят — команды копятся в канале; controller `AppEvent` loop не
  блокируется. Modal/topmost/no-activate/дедлок — spike (§11).
- **Горячие клавиши (B2).** `RegisterHotKey` + `WM_HOTKEY` для двух слотов из
  `HotkeyConfig`; `SetHotkeys` снимает старые (`UnregisterHotKey`) и регистрирует новые.
  Если новый набор не регистрируется — старые остаются активными, наружу уходит
  `HotkeyConflict`, контроллер сохраняет прежнее сочетание в `AppSettings`.
- **Единственный экземпляр (M4).** Первый экземпляр держит именованный mutex
  `Local\VibeAim.SingleInstance` и именованный event `Local\VibeAim.Activate`. Второй
  экземпляр, не получив mutex, делает `OpenEvent` + `SetEvent` и выходит. Message loop
  первого ждёт event (`MsgWaitForMultipleObjects`) и по нему публикует
  `SecondInstanceLaunched`; контроллер показывает редактор. Реализация —
  `single_instance.rs`; **guard до destructive cleanup** (`Store::open` non-destructive) —
  §5.8, gate `G-SI`. Windows runtime (UIPI/сессии) — spike (§11).
- **Завершение (B7).** `PlatformCommand::Shutdown` (после `wake`, обычно через
  `PlatformHandle::request_shutdown`) → `PostQuitMessage`, удаление трея/оверлея,
  освобождение mutex/event, сигнал completion (`done`) и выход потока; владелец handle
  затем вызывает `join(timeout)` (ждёт `done`, затем `thread.join()`). «Выход» из трея
  (`TrayQuit`) инициирует общий shutdown контроллера (см. §5.8), а не завершает процесс
  из платформенного потока.

Платформа **не** делает: не читает пресеты, не рендерит, не знает про egui, не пишет
файлы, не выполняет инъекций/перехвата/автоматизации ввода.

### 5.7 Редактор: граница (`vibe_editor`)

Редактор — чистый egui-UI над рабочим состоянием; он не делает файловый IO и не зовёт
Win32. Взаимодействие — через эффекты наружу. `EditorEffect` — это
`vibe_core::events::EditorEvent` (re-export), поэтому редактор может слать
`AppEvent::Editor(..)` в общий канал без зависимости от `vibe_app`.

```rust
pub struct EditorInput {
    pub preset: Preset,                 // снимок draft-пресета (M2)
    pub draft_revision: u64,            // монотонная версия для кэша предпросмотра
    pub assets: Arc<AssetCache>,        // shared decode, без копий на кадр (M-8)
    pub presets: Vec<PresetSummary>,
    pub monitors: Vec<MonitorInfo>,          // B1: доступные мониторы (тип из vibe_core)
    pub selected_monitor: Option<MonitorId>, // B1
    pub overlay_visible: bool,
    pub dirty: bool,                    // есть несохранённые изменения
    pub platform_error: Option<String>, // показать причину конфликта/ошибки
    pub hotkeys: HotkeyConfig,
    // ОТСУТСТВУЕТ в текущем EditorInput: editor_prefs не передаются (G-PREFS).
}

pub enum EditorEffect {                 // = vibe_core::events::EditorEvent
    Save { preset: Preset, base_revision: u64 },          // fence: реализовано
    SaveAs { preset: Preset, new_name: String, base_revision: u64 }, // fence: реализовано
    RenamePreset(PresetId, String),     // F5: только name; id/slug неизменен
    ExportPreset,                       // request-only: SaveBundle, текущий draft
    ImportPreset,                       // request-only: OpenBundle, ≠ PNG-ассет
    NewPreset(StartMode),               // FourBeams | Empty
    OpenPreset(PresetId),               // B3: открыть существующий пресет
    Duplicate(PresetId),
    Delete(PresetId),
    PickPng(PngIntent),                 // F1: Add | Replace(ElementId), диалог в platform
    AddAsset(PathBuf),                  // путь уже известен (drag-drop/тесты)
    ReplaceAsset { element: ElementId, path: PathBuf },
    SelectMonitor(MonitorId),           // B1: сменить монитор оверлея
    SetHotkeys(HotkeyConfig),           // B2: переназначить сочетания
    ToggleOverlay(bool),
    OverlayDirty { preset: Preset, base_revision: u64 },  // M2 + fence: реализовано
    SetEditorPrefs(EditorPrefs),        // НЕ реализовано: controller не обрабатывает (G-PREFS)
    DiscardChanges,                     // B3: подтверждённый отказ от изменений
    Close,                              // B7: скрыть редактор (не выход)
}
```

**Статус payload и fencing.** В текущем коде `vibe_core::events::EditorEvent::{Save,
SaveAs, OverlayDirty}` уже несут `base_revision`, и `vibe_app::controller` отвергает
payload при несовпадении с `draft.revision` (stale) без мутации draft. `EditorInput`
по-прежнему **не содержит** `editor_prefs`: EditorPrefs не передаются в UI и не
сохраняются (G-PREFS).

**Контракт конкурентности (revision fencing).** Единый `AppEvent` канал даёт FIFO только
для одного отправителя; platform-события и controller-side действия (save, discard,
open preset, rename) могут менять `draft.revision` между кадрами редактора. Поэтому
полный `Preset` в `OverlayDirty`/`Save`/`SaveAs` должен нести `base_revision` —
`synced_revision` рабочей копии редактора на момент коммита. Контроллер применяет
эффект только при `base_revision == draft.revision`; иначе отвергает как stale, **не**
меняет `draft`, ставит статус/ошибку и переопубликовывает authoritative snapshot.
Редактор трактует stale-rejection как failed commit и пересинхронизируется, не затирая
более новые правки. Это предотвращает перезапись свежего draft старым полным пресетом
после discard/open/save. Статус: **fencing реализован** (events + controller, helper
`check_base_revision` покрыт unit-тестами); сквозной/Windows прогон gate `G-REV-FENCE` —
pending.

**Транспорт controller → eframe (F3).** `EditorInput` и флаг показа передаются без
`Receiver` и без блокировки кадра:

```rust
#[derive(Clone)]
pub struct EditorBridge { // vibe_editor::bridge — отдельный src/bridge.rs
    input: Arc<RwLock<Option<Arc<EditorInput>>>>, // None до первого publish
    show: Arc<AtomicBool>,                        // старт: false (окно скрыто)
    quit: Arc<AtomicBool>,                        // запрос завершения процесса
    ctx: egui::Context,
}
impl EditorBridge {
    pub fn new(ctx: egui::Context) -> Self;
    pub fn publish(&self, input: EditorInput); // Some(input) + show=true + request_repaint
    pub fn take_show(&self) -> bool;          // swap(false); true только после publish
    pub fn snapshot(&self) -> Option<Arc<EditorInput>>; // None до первого publish
    pub fn request_quit(&self);               // quit=true + request_repaint
    pub fn take_quit(&self) -> bool;          // swap(false)
}
```

- `EditorBridge` живёт в `vibe_editor::bridge` — отдельный `src/bridge.rs`. `vibe_app`
  использует только его публичный API, обратной зависимости editor→app нет.
- Контроллер вызывает `publish(input)`: bridge принимает `EditorInput` (Arc-поля внутри),
  под коротким write-lock меняет `Option<Arc<EditorInput>>` на `Some(input)`, ставит
  `show = true` и сам вызывает `egui::Context::request_repaint()`. `vibe_app` не зависит
  от `egui` напрямую.
- `EditorApp` в начале кадра (`logic`/`ui`) вызывает `take_show()` и `snapshot()`
  (короткий read-lock); рендер идёт **вне** лока, глубокого клона нет. `take_show()`
  возвращает `true` только после `publish`; `EditorApp` в этом случае один раз за запрос
  шлёт `ViewportCommand::Visible(true)` — не на каждом кадре и не до `publish`.
- Lock poisoning: `PoisonError::into_inner()` — восстановление без паники; пометить
  состояние и продолжить.
- **`snapshot` — безопасный `Option`.** До первого `publish` `snapshot()` возвращает
  `None`; `EditorApp` не разыменовывает и не рендерит `None` (нет паники). После
  `publish` — `Some(Arc<EditorInput>)`.
- **Первое окно скрыто до `publish`.** `show` стартует `false`; окно создаётся/стартует
  скрытым (`ViewportBuilder::with_visible(false)`) и показывается только тогда, когда
  `take_show()` вернул `true` (`ViewportCommand::Visible(true)`), что возможно лишь после
  `publish`. Скрытый редактор не читает и не рендерит.
- **Граница создания `EditorApp`/eframe (G0 API).** `vibe_editor` предоставляет
  `EditorApp` — тип, реализующий `eframe::App`; он владеет transient mirror (`UiState`,
  локальная рабочая копия, кэш предпросмотра) и **клонированный** `EditorBridge`
  (`EditorBridge: Clone`, не `Arc<EditorBridge>`). Точный зафиксированный API eframe 0.38:
  - `impl eframe::App for EditorApp` реализует `logic(&mut self, &egui::Context,
    &mut eframe::Frame)` (скрытый путь) и `ui(&mut self, &mut egui::Ui,
    &mut eframe::Frame)` (видимый путь); оба берут `snapshot()` и ничего не рисуют при
    `None`. Метода `update` в контракте нет.
  - Creation hook: `pub fn app_creator(on_bridge: impl FnOnce(EditorBridge) + 'static)
    -> eframe::AppCreator<'static>`; closure получает `CreationContext` (`cc`), делает
    `EditorBridge::new(cc.egui_ctx.clone())`, вызывает `on_bridge(bridge.clone())`
    (one-shot handoff контроллеру) **до** возврата и возвращает
    `Ok(Box<dyn eframe::App>)` с `EditorApp::new(bridge)`.
  - Скрытый старт: `hidden_native_options() -> eframe::NativeOptions` c
    `viewport: egui::ViewportBuilder::default().with_visible(false)`; запуск —
    `eframe::run_native(app_name, hidden_native_options(), app_creator(on_bridge))`
    (обёрнут в `run_hidden`), ошибка — `eframe::Result`.
  - Контракт: bridge существует до первого кадра `EditorApp`; контроллер не публикует до
    передачи bridge; `EditorApp` владеет своим клоном bridge, контроллер — своим.
  - **Статус:** форма API 0.38 (`logic`/`ui`, `AppCreator`, `run_native`,
    `ViewportBuilder`) зафиксирована в G0; в текущем коде `logic`/`ui` уже вызывают
    `take_show()`/`take_quit()` и отправляют `ViewportCommand::Visible(true)`/`Close`.
    Windows runtime (реальный скрытый старт/показ/закрытие) остаётся pending (§11, п.3,
    п.18).

- **Authoritative Draft vs transient mirror (M2, F2).** Контроллер держит
  `Draft { preset, assets: Arc<AssetCache>, dirty, revision }` — **authoritative**
  источник истины. Редактор держит **transient mirror** (`UiState` + локальная рабочая
  копия): не персистит, не является источником истины и не переживает кадр как владелец.
  Синхронизация — по `draft_revision` через `EditorBridge`. На commit редактор отдаёт
  `OverlayDirty { preset, base_revision }`; контроллер принимает только при
  `base_revision == draft.revision`, валидирует, заменяет `draft.preset`, инкрементит
  `revision`, ставит `dirty = true`, обновляет mirror и оверлей. Stale payload
  отвергается без мутации draft (см. «Контракт конкурентности» выше).
- **Предпросмотр и кэш.** Редактор рендерит `vibe_render::render` из своей **локальной
  рабочей копии** при изменении ключа `(local_revision, selected_monitor, assets_ptr)`,
  поэтому предпросмотр обновляется сразу на правку; иначе использует закэшированный
  `AimImage` (текстура egui). Скрытый редактор не рендерит. Контроллер рендерит оверлей
  в `update_overlay` при committed изменении/смене монитора/DPI; отдельного
  persistent image-кэша у контроллера нет. Оба вызывают один и тот же `render` с
  `RenderOptions::default()` и одним `AssetCache`; **preview-only override
  supersample отсутствует**. Различается только момент коммита. Режимы показа: «1:1» и
  «увеличение с пиксельной сеткой»; сетка — только представление и в буфер не попадает.
  Один и тот же work/samples budget (§5.3) применяется к обоим путям (общий `render`).
- **Альфа для egui.** Буфер premultiplied; представление альфы, ожидаемое текстурой
  egui, **проверить** (при необходимости конвертировать premultiplied→straight в
  редакторе, не меняя буфер).
- **Свойства.** Слева — список элементов, в центре — предпросмотр, справа — свойства
  выбранного элемента. Правка затрагивает только выбранный элемент. Для `ImageBeam`
  `anchor_norm` выбирается кликом по PNG в предпросмотре; клик переводится в долю 0..1
  по каждой оси и коммитится как обычная правка.
- **Монитор (B1).** Список мониторов и текущий выбор приходят в `EditorInput`;
  изменение выбора — `EditorEffect::SelectMonitor(MonitorId)`. Редактор не зовёт Win32.
- **UI-local edit state и debounce (M-9).** Редактор держит `UiState` (выделение, скролл,
  текстовые буферы, активный drag). `EditorInput.preset` применяется к рабочей копии
  только при смене `draft_revision` и если поле не редактируется сейчас; `OverlayDirty`
  отправляется на commit/debounce (потеря фокуса, подтверждение значения, ~150 ms), а не
  на каждый символ. Контроллер применяет, инкрементит `revision` и эхом возвращает;
  редактор игнорирует эхо для полей в активном редактировании — ввод не «прыгает».
- **Ассеты и PNG (M-1, M-8, F1).** `assets` — `Arc<AssetCache>`; PNG декодируется один раз
  при импорте, редактор и рендерер получают `Arc`-клоны без копий на кадр.
  Добавление: `PickPng(PngIntent::Add)` → контроллер шлёт
  `PlatformCommand::PickFile { request: OpenPng(Add) }` + `wake` → платформа публикует
  `PlatformEvent::FilePicked { path, request }` → при `Some(path)` контроллер вызывает
  `Store::import_png_from_path(draft_id, path)` (валидирует путь/лимиты, staging) →
  добавляет `ImageBeam`. Отмена (`None`) — no-op.
  Замена: `PickPng(PngIntent::Replace(element))` → `OpenPng(Replace(element))` →
  `replace_png_from_path`; `request` уже несёт `ElementId`, отдельный pending не нужен;
  меняются только файл/байты, `size_px`, `anchor_norm`, `position_px`, `rotation_deg`
  сохраняются. Если `element` не `ImageBeam` — типизированная ошибка, draft не меняется.
  `AddAsset(PathBuf)`/`ReplaceAsset { .. }` — только для уже известного пути
  (drag-drop/тесты); store всё равно валидирует.
- **Импорт/экспорт пресета (request-only).** `ImportPreset` → `PickFile { OpenBundle }`;
  контроллер после `FilePicked` вызывает `Store::import_preset(path)`. `ExportPreset` →
  `PickFile { SaveBundle }`; после `FilePicked` контроллер вызывает
  `Store::export_preset(draft.preset, draft.assets, path)` (работает и без сохранения).
  `AddAsset`/`ReplaceAsset` меняют только ассеты текущего черновика и не являются
  импортом пресета.
- **SaveAs и переименование (M-10, F5).** `SaveAs` создаёт **новый** `PresetId`
  (`save_preset_as`), старый пресет не меняется. `RenamePreset` меняет только
  `Preset.name` (`rename_preset`); slug/id неизменен, файлы не перемещаются. Коллизии и
  merge staging — §5.4.
- **Несохранённые изменения (B3).** Редактор держит `PendingAction`
  (`OpenPreset(id) | NewPreset(mode) | Close`). Если `dirty`, показывает модальный
  диалог Save / Discard / Cancel:
  - Save → `Save { preset, base_revision }`, после подтверждения контроллера —
    `PendingAction`;
  - Discard → `DiscardChanges`, затем `PendingAction`;
  - Cancel → `PendingAction` сбрасывается.
  Без `dirty` действие выполняется сразу. `OpenPreset`/`NewPreset`/`Close` никогда не
  выполняются в обход диалога.
- **EditorPrefs / UI prefs (статус).** `AppSettings.editor: EditorPrefs { zoom,
  show_grid, show_center_guides }` существует, валидируется и сериализуется, но **не
  связан** с UI: `UiState::new` жёстко ставит `zoom = 4.0`, `show_grid = true`,
  `show_center_guides = true`, а `EditorInput` не несёт prefs. Изменения в UI не
  сохраняются. Требуемая правка: `EditorInput.editor_prefs`, инициализация `UiState` из
  него и `EditorEffect::SetEditorPrefs(EditorPrefs)` → контроллер пишет `AppSettings`
  (debounced, тем же атомарным путём). Альтернатива — явно объявить UI prefs
  non-persistent в v1, но тогда поле в схеме нужно пометить как reserved. Gate
  `G-PREFS` (§9).
- **Границы.** Редактор не знает путей: import/export/PNG идут request-only через
  `PickFile`/`FilePicked`; исключение — `AddAsset`/`ReplaceAsset` для уже известного
  пути (drag-drop/тесты). Редактор не пишет файлы, не трогает оверлей напрямую — только
  `EditorEffect`, отправляемый как `AppEvent::Editor(..)`.

**Потоковая модель (важно для egui/eframe):**

- `eframe`/`winit` event loop живёт на **главном** потоке весь процесс; редактор
  скрывается/показывается, а не уничтожается (пересоздать event loop нельзя).
  Скрытый редактор не запрашивает перерисовку (нет постоянного цикла).
- **Закрытие vs выход (B7).** Кнопка закрытия окна редактора → `EditorEffect::Close`
  → скрыть (`ViewportCommand::Visible(false)`), процесс живёт в трее. Выход только из
  трея (`TrayQuit`): контроллер шлёт `AppEvent::QuitRequested`, просит eframe закрыться
  (`ViewportCommand::Close`), затем `PlatformCommand::Shutdown`; после `join` потоков с
  таймаутом, если eframe не завершился, — аварийный `std::process::exit(0)` после
  удаления трея/оверлея. Точное поведение `ViewportCommand::Close` для скрытого окна —
  spike (§11).
- Платформенный поток (оверлей, трей, хоткеи, мониторы) — отдельный, со своим message
  loop.
- **Контроллер** (`vibe_app::controller`) — отдельный поток: владеет `Store`, `Draft`,
  состоянием и кэшем оверлея; обрабатывает единый `AppEvent` (§5.8), оркестрирует
  рендер→оверлей. Будит скрытый редактор через `EditorBridge::publish` (F3), без
  прямого `egui` в `vibe_app`.
- Альтернатива (вариант B): собственный Win32+egui backend без `winit`, один message
  loop на всё. В текущем коде выбран `eframe`; альтернатива не реализуется (см. §12).

### 5.8 `vibe_app` — composition root

```rust
pub enum AppEvent {          // vibe_core::events::AppEvent (re-export)
    Platform(PlatformEvent),
    Editor(EditorEvent),     // = EditorEffect
    QuitRequested,          // tray Quit / shutdown signal
}
```

- **Порядок старта (B6, init) — фактический.** `vibe_app::wiring::run` делает:
  1) per-monitor DPI awareness v2 до любых окон; 2) `paths::appdata_root`;
  3) `Store::open` — **non-destructive**: создаёт `root`/`presets`/`drafts`, если нужно, но
  не удаляет `.tmp-*`, drafts или артефакты прерванного save; 4) `load_settings` —
  read-only (нужен для сохранённых хоткеев; при ошибке — `default`, файл не
  перезаписывается); 5) `Win32Platform::start` — запускает platform thread, внутри
  которого: повторная проверка DPI, затем single-instance acquire **до создания окон**.
  Если primary — guard удерживается, создаются окна/трей/хоткеи. Если second —
  `signal_first_instance()` (`OpenEventW`/`SetEvent`, до 20 попыток по 50 мс),
  platform thread возвращает ошибку с кодом `0x5641_0002`, а `wiring` молча
  завершается (`Ok(())`), не доходя до cleanup, контроллера и eframe;
  6) **только primary**: `Store::cleanup_after_startup` — destructive maintenance
  (recover swaps → orphan drafts → `.tmp-*`); 7) поток контроллера с единственным
  `Receiver<AppEvent>`; 8) `run_hidden`/eframe на главном потоке с one-shot handoff
  `EditorBridge`. Settings читаются до guard, но это только чтение; пресеты
  контроллер загружает уже после cleanup.

  **Second instance, точно:** второй процесс открывает store (создание layout
  идемпотентно и ничего не удаляет), читает `settings.json`, затем падает на
  single-instance acquire, сигналит primary и выходит. Primary в своём message loop
  получает `SecondInstanceLaunched` и контроллер открывает редактор. Destructive
  cleanup, импорт/сохранение пресетов и окна второй экземпляр не выполняет.

  **Почему это безопасно:** `cleanup_temp_files` удаляет `.tmp-*`, а
  `cleanup_orphan_drafts` — drafts без сохранённого пресета; оба вынесены в
  `cleanup_after_startup` и вызываются только после подтверждённого primary. `Store::open`
  не удаляет ничего, поэтому второй экземпляр не может задеть in-flight файлы primary.
  Правило: **single-instance guard до destructive cleanup; `Store::open` —
  non-destructive**. Gate `G-SI` (§9).

  **Остаток API (не блокирует G-SI):** `Win32Platform::start` по-прежнему совмещает
  acquire guard и создание окон; отдельного preflight
  (`claim_instance`/`SingleInstanceGuard`) нет, а `SECOND_INSTANCE_CODE` в `wiring.rs`
  продублирован константой. Preflight остаётся опциональной чисткой API; безопасность
  порядка достигнута non-destructive `Store::open` и отложенным cleanup.
- **Единый AppEvent (M5, M-2).** `AppEvent` живёт в `vibe_core::events` (plain data), чтобы
  и платформа, и редактор зависели только от core. `Platform::start` получает
  `Sender<AppEvent>` и шлёт `AppEvent::Platform(..)`; `PlatformHandle` **не** содержит
  `Receiver`. Редактор шлёт `AppEvent::Editor(..)`. Контроллер владеет единственным
  `Receiver<AppEvent>` и обрабатывает оба источника в одном цикле `while let Ok(ev) =
  rx.recv()`. Второго канала/мультиплексирования нет.
- **Draft (M2, F2).** Контроллер владеет **authoritative** `Draft { preset,
  assets: Arc<AssetCache>, dirty, revision }`, `AppSettings` и кэшем оверлея; редактор —
  transient mirror (§5.7). Применяет `EditorEffect`, сохраняет через `Store` (§5.4;
  `save_preset` — whole-directory build + swap, recovery на следующем startup;
  остаточные gap'ы для new-preset creation/durability отмечены в §5.4), пересчитывает
  размещение (`monitor.rect` + геометрический центр + `origin_offset`, затем `round(...)`,
  §5.1) и обновляет оверлей через `PlatformCommand::Overlay` + `wake`. Полные
  `Preset`-payload (`OverlayDirty`/`Save`/`SaveAs`) принимаются только при
  `base_revision == draft.revision`; stale payload отвергается без мутации и
  переопубликовывается (§5.7; код реализован, gate `G-REV-FENCE` — e2e/Windows pending).
- **Editor effect dispatch (F1, F5).** Контроллер — единственное место, где `EditorEffect`
  превращается в действия:
  `PickPng(intent)` → `PlatformCommand::PickFile { request: OpenPng(intent) }` + `wake`;
  `ImportPreset` → `PickFile { OpenBundle }`; `ExportPreset` → `PickFile { SaveBundle }`;
  `FilePicked { path: Some(p), request }` → dispatch: `OpenPng` → `Store` import/replace;
  `OpenBundle` → `Store::import_preset`; `SaveBundle` → `Store::export_preset(current draft)`;
  `SelectMonitor(id)` → `AppSettings` + recompute placement;
  `SetHotkeys(cfg)` → `PlatformCommand::SetHotkeys(cfg)` + `wake`;
  `ToggleOverlay(b)` → `OverlayCommand`/`Hide` + settings;
  `NewPreset(mode)` → `allocate_preset_id` + новый Draft (staging);
  `OpenPreset`/`Duplicate`/`Delete` → `Store`;
  `Save { preset, base_revision }`/`SaveAs { preset, new_name, base_revision }` → проверка
  fence, затем `Store` (§5.4, F5); `RenamePreset` → `Store`;
  `AddAsset`/`ReplaceAsset` → `Store` (путь уже известен);
  `SetEditorPrefs(prefs)` → **не реализовано**: контроллер его не обрабатывает (G-PREFS);
  `OverlayDirty { preset, base_revision }` → `Draft` + рендер; `Close` → hide;
  `DiscardChanges` → staging discard.
- **Пробуждение редактора (F3).** Контроллер вызывает `EditorBridge::publish(input)`;
  bridge сам делает write-lock (`Some(input)`) + `show = true` + `request_repaint`.
  `vibe_app` не зависит от `egui` напрямую. `EditorApp` (`logic`/`ui`) делает
  `take_show()` + `snapshot()`; `snapshot()` — `Option`, до первого `publish` равен `None`
  и не рендерится; без `Receiver` и без блокировки кадра. Lock poisoning — `into_inner()`.
- **Восстановление при старте:** последний пресет, монитор, видимость, хоткеи,
  `AppSettings.editor` (zoom/grid/guides — **только после** реализации `G-PREFS`;
  сейчас prefs читаются из схемы, но UI их не применяет и не сохраняет).
- **Выход (B7).** `AppEvent::QuitRequested` (из `TrayQuit`):
  1. `ViewportCommand::Close` для eframe; 2. `PlatformHandle::request_shutdown()`
  (первый `send(Shutdown)` + `wake`); 3. `PlatformHandle::join(timeout)` — ждёт
  completion-сигнал платформенного потока (`done.recv_timeout`), затем немедленный
  `thread.join()`, без блокирующего `std::thread::join` «с таймаутом»; 4. при
  `PlatformJoinError::Timeout` или незавершённом eframe — `std::process::exit(0)` после
  удаления трея/оверлея. Гарантирует отсутствие оставшегося процесса.

---

## 6. Швы для тестов (test seams)

- **`vibe_core`:** unit/property-тесты нормализации углов, поворота, скругления,
  границ; `render_bounds` (в т.ч. пустая композиция → `1×1`); чётность `W/H`; лимиты
  буфера с `checked_*`; `events` (AppEvent/PlatformEvent/EditorEvent) как plain data;
  serde round-trip; миграции версий; отклонение невалидных данных.
- **`vibe_render`:** golden-image тесты — **только Windows MSVC target**, headless, без
  GPU; сравнивают байты/хеш для фиксированного набора (пустой, 4 луча, асимметрия, PNG,
  `Crisp`/`AntiAliased`, чётный/нечётный монитор); фиксируют rustc/toolchain.
  Кросс-платформенная побайтовая идентичность не заявляется. Плюс детерминизм,
  симметрия, `MissingAsset`, инвариант premultiplied, «предпросмотр = нативный буфер».
- **`vibe_store`:** временный каталог; атомарность при сбое записи; повреждённый файл
  не затирает рабочий; `UnsupportedVersion` не трогает файл; экспорт/импорт без исходных
  PNG; лимиты PNG; `*_from_path` валидирует путь; staging/discard черновика; экспорт
  несохранённого черновика; replace сохраняет метаданные элемента; import/export по
  путям из `FilePicked`.
- **`vibe_platform_win`:** Win32-вызовы за трейтом `Win32Api`, чтобы логику (выбор
  монитора, состояние при `DisplaysChanged`/`MonitorLost`, wake, перерегистрация
  хоткеев и конфликт, single-instance сигнал, file-dialog request/response
  `OpenPng`/`OpenBundle`/`SaveBundle`, shutdown) гонять на фейке. Реальное поведение окна
  — интеграционная проверка на Windows.
- **`vibe_editor`:** `EditorEffect` тестируется без окна (чистая логика состояния);
  `PendingAction` + Save/Discard/Cancel; `UiState`/debounce; `PickPng`/`ImportPreset`/
  `ExportPreset` (request-only) и `ReplaceAsset` (метаданные сохраняются); `EditorBridge`
  (lock poisoning, init после `egui::Context`); `Arc<AssetCache>`; кэш предпросмотра.
  Предпросмотр 1:1 проверяется **после** интеграции `vibe_render`.
- **`vibe_app`:** сквозные тесты с фейковой платформой и фейковым хранилищем, реальным
  рендерером; единый `AppEvent` (порядок и shutdown); dispatch `PickFile`/`FilePicked`
  по `request` (OpenPng/OpenBundle/SaveBundle).

---

## 7. Зависимости Cargo (обоснование)

Версии не фиксируем в документе — выбираем актуальные стабильные при настройке и
фиксируем в `Cargo.lock`. Точные имена feature-групп `windows` **сверить** с выбранной
версией крейта.

| Крейт | Зависимости | Обоснование |
|---|---|---|
| workspace | — | `[workspace]`, общие `[profile.release]`; без внешних зависимостей |
| `vibe_core` | `serde` (derive) | Единственный источник формата; derive убирает ручной код схемы |
| `vibe_render` | — | Чистая математика/растеризация; внешние крейты не нужны |
| `vibe_store` | `serde`, `serde_json`, `png` | JSON — человекочитаемая версионируемая схема; `png` — минимальный чистый Rust-декодер (вместо тяжёлого `image`) |
| `vibe_platform_win` | `windows` | Официальный Win32-биндинг; feature-группы: WindowsAndMessaging, Gdi, Shell, HiDpi, Foundation, LibraryLoader, Threading, Input.KeyboardAndMouse, **Win32_UI_Controls_Dialogs** (`GetOpenFileNameW`/`GetSaveFileNameW`) |
| `vibe_editor` | `egui`, `eframe`, `vibe_core`, `vibe_render` | `egui` — UI, `eframe` — оконный backend; альтернатива своему backend дороже (см. §12) |
| `vibe_app` | все workspace-крейты, `eframe` (event loop), `serde_json` (при необходимости) | Composition root; `egui` напрямую не нужен — `request_repaint` инкапсулирован в `EditorBridge` |
| dev-deps | `tempfile` | Безопасные временные каталоги в тестах хранилища |

Сознательно **не** добавляем:

- `directories` — путь разрешает `vibe_app` через окружение/known folder.
- `rfd` — файловый диалог: `GetOpenFileNameW` в platform (`Win32_UI_Controls_Dialogs`);
  `rfd` не добавляем.
- `image` — **не прямая** зависимость: нужен только PNG, берём `png`. Может приходить
  транзитивно через `egui`/`eframe`; это допустимо.
- `zip` — бандл делаем своим контейнером или каталогом.
- `uuid`/`rand` — **не прямые**: идентификаторы детерминированные/последовательные;
  транзитивные появления допустимы.
- `bytemuck` — **не прямая**: конверсию RGBA↔BGRA делаем явным копированием;
  транзитивные появления допустимы.
- `thiserror`/`anyhow` — по желанию; если брать, то только `thiserror` и только как
  удобство, не как архитектурную зависимость.
- `log`/`env_logger` — не обязательны для v1; при необходимости добавить отдельным
  решением.

Запрет выше относится к **прямым** зависимостям в `Cargo.toml` наших крейтов.
Транзитивные `image`, `uuid`, `bytemuck`, `rand` и подобные, приходящие через
`egui`/`eframe`/`windows`, не считаются нарушением; документ **не утверждает**, что их
нет в `Cargo.lock`. G0/G6 проверяют отсутствие прямых deps и соответствие §4, а не
пустоту транзитивного графа.

---

## 8. Этапы и раздача независимых задач (disjoint ownership)

**Принцип: сначала заморозка компилируемых сигнатур, потом параллельная реализация.**
Волна 0 фиксирует не только типы core, но и **все публичные API-сигнатуры** из §5.2–5.8
как заглушки, которые компилируются вместе (`cargo check --workspace`). Только после
этого волны 1–2 идут параллельно: каждый исполнитель компилируется против замороженных
сигнатур соседей, не дожидаясь их реализации.

Волна 0 — **контракты и каркас** (интегратор). Создаёт workspace, все крейты-заглушки
с точными публичными сигнатурами из §5 (типы, enum, trait, функции, feature-флаги),
`tests/`. `cargo check --workspace` зелёный на `todo!()`/`unimplemented!()`. Владеет
`Cargo.toml`, `Cargo.lock`, `tests/`, заглушками всех крейтов. Gate **G0**.

Волна 1 — **ранний запуск** (параллельно, против замороженных сигнатур):

- **T1 (platform probe).** `vibe_platform_win` + `examples/overlay_probe.rs`: layered
  click-through no-focus окно с тестовым прицелом, доказательство на Win10/11.
  Владеет `crates/vibe_platform_win/**`. Зависит от сигнатур `AimImage`/`MonitorInfo`.
- **T2 (core impl).** `vibe_core`: модель, геометрия, `bounds`/лимиты, валидация,
  `AimImage`, `AppSettings`, схема + тесты. Владеет `crates/vibe_core/**`.
  Gate **G2 (типы заморожены)**.

Волна 2 — **независимые части** (параллельно, после G2; каждый компилируется против
замороженных сигнатур core/render):

- **T3 (render).** `vibe_render`: растеризатор, `render_bounds`, лимиты, golden-тесты.
  Владеет `crates/vibe_render/**`.
- **T4 (editor).** `vibe_editor`: список, предпросмотр+кэш, свойства, `EditorEffect`,
  `PendingAction`. Зависит от **сигнатуры** `vibe_render::render` (не от реализации) и
  `MonitorInfo`/`HotkeyConfig` из core. Владеет `crates/vibe_editor/**`.
- **T5 (store).** `vibe_store`: атомарность, схема/миграции, PNG, бандлы, `AppSettings`.
  Владеет `crates/vibe_store/**`.
- **T6 (platform hardening).** трей, хоткеи (B2), мониторы, single-instance (M4), wake
  (M3), DPI (B6), shutdown (B7). Владеет `crates/vibe_platform_win/**` (после T1).

Порядок зависимостей (жёсткий): `core` (типы+сигнатуры) → {`render` сигнатура,
`store` сигнатура, `platform` сигнатура, `editor` сигнатура} → реализации → `app`.
Запрещены рёбра, обратные этому порядку; `editor` видит `render` только по сигнатуре.

**Проверка editor-preview.** Код `vibe_editor` (T4) пишется параллельно против
замороженной сигнатуры `render`, но проверка «предпросмотр = буфер» (G3) — **после**
интеграции `vibe_render` (T3). До этого T4 использует заглушечный render и не заявляет
1:1. G3 принадлежит T3, G5 — интегратору; порядок gate явный.

Волна 3 — **сборка** (интегратор): `vibe_app` (`main`, `AppEvent`, контроллер,
проводка, пути, DPI-порядок, shutdown). Владеет `crates/vibe_app/**`, общими файлами.
Gate **G5**.

Волна 4 — **приёмка** (ревьюер/проверяющий/документация): ревью Rust и Win32, прогоны
Windows, замеры, инструкция, список ограничений. Не меняет чужие крейты без возврата
задачи владельцу. Gate **G6**.

Правила раздачи: у каждого пути один владелец; исполнитель не редактирует чужие крейты
и общие файлы; при нужде в изменении контракта — запрос интегратору, который правит
заглушку/манифест. Исполнитель сдаёт список изменённых файлов, команды проверок и
результаты.

---

## 9. Интеграционные gates

- **G0 — каркас и заморозка сигнатур (владелец: интегратор).**
  `cargo check --workspace` на заглушках; публичные сигнатуры §5.2–5.8 зафиксированы,
  включая `PngIntent`, `FileDialogRequest`, `PlatformCommand::PickFile`,
  `PlatformEvent::FilePicked`, `EditorEffect::PickPng`/`ImportPreset`/`ExportPreset`,
  `EditorInput`, `EditorBridge` (`publish`, `take_show`, `snapshot -> Option<...>`),
  жизненный цикл `PlatformHandle` (`request_shutdown`/`is_finished`/timed `join` через
  completion-канал, §5.6), точный eframe-контракт (`eframe::App::logic`/`ui`,
  `app_creator`/`run_native`, скрытый `ViewportBuilder::with_visible(false)`, §5.7),
  общие геометрические хелперы, `checked_buffer_len`; work-budget реализован в
  `vibe_render` (см. §5.3);
  `vibe_platform_win` включает feature `Win32_UI_Controls_Dialogs` для
  `GetOpenFileNameW`/`GetSaveFileNameW`; граф зависимостей соответствует §4, прямых
  deps `image`/`uuid`/`bytemuck` нет (транзитивные допустимы, §7). Статус: **approved
  (контракт); eframe 0.38 API — форма зафиксирована и может быть уже подтверждена
  компиляцией G0; Windows runtime spike — pending**. Текущий G0-stub
  `PlatformHandle::join(self)` без таймаута приводится к этому контракту отдельной
  правкой кода (в этом документе код не меняется).
- **G1 — ранний запуск (владелец: T1/platform).** Оверлей виден, клики проходят, фокус
  не захватывается; подтверждено на Windows 10 и 11 с доказательствами. Если провал —
  приоритет у устранения проблемы и воспроизводимого отчёта.
- **G2 — core заморожен (владелец: T2/core).** Типы и `AppSettings` заморожены;
  тесты валидации/миграций, `render_bounds` (в т.ч. пустая → `1×1`), чётность `W/H`,
  лимиты до аллокации — зелёные.
- **G3 — render и совпадение 1:1 (владелец: T3/render, после интеграции render).**
  Golden-тесты детерминизма; пустой пресет; `MissingAsset`; тест доказывает, что
  предпросмотр использует тот же `AimImage`, что и оверлей, без сетки/зума в буфере.
  Проверка editor-preview ставится после T3, хотя код T4 пишется параллельно.
- **G4 — хранилище (владелец: T5/store).** Round-trip, атомарность одного файла,
  повреждённый файл не затирает рабочий, импорт без исходных PNG, `AppSettings`/хоткеи.
  **Не закрывает** crash-consistency между assets и `preset.json`; для этого — `G8`.
- **G5 — сквозной сценарий (владелец: интегратор).** Запуск → редактор → правка →
  сохранение → перезапуск → восстановление; выбор монитора; открытие пресета с
  несохранёнными изменениями (Save/Discard/Cancel); добавление/замена PNG у `ImageBeam`
  (метаданные сохраняются); экспорт несохранённого черновика; rename; переназначение и
  конфликт хоткея; повторный запуск (M4); смена разрешения/монитора/DPI; закрытие
  редактора = скрытие; выход из трея без остатка (B7).
- **G6 — приёмка (владелец: ревьюер/проверяющий).** `cargo fmt --all -- --check`,
  `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`,
  `cargo build --release` на Windows; проверка release-бинарника; замеры CPU/памяти/GPU
  при закрытом/открытом редакторе; постоянная перерисовка статического оверлея —
  дефект.
- **G7 / G-SI — single-instance до destructive cleanup.** Требование §5.8: destructive
  cleanup хранилища выполняется только в primary; `Store::open` non-destructive.
  Фактический порядок: `Store::open` → `load_settings` (read-only) → platform start
  (single-instance acquire) → `Store::cleanup_after_startup` → controller → eframe.
  Второй экземпляр сигналит primary и выходит до cleanup. Критерии: (a) тест
  non-destructive open + cleanup поведение store — **есть**
  (`open_is_non_destructive_for_a_second_instance`), composition-root order test —
  **pending**; (b) на Windows — primary с активным unsaved draft + второй запуск: draft
  и `.tmp-*` primary не удалены, второй процесс завершился — **pending**; (c) первый
  получает `SecondInstanceLaunched` и открывает редактор — **pending**. Статус: **код
  порядка соответствует (non-destructive open, cleanup после guard); Windows runtime —
  pending**; optional preflight API (`claim_instance`) не реализован, но не требуется
  для безопасности.
- **G8 / G-STORE-CRASH — crash consistency и recovery.** Реализовано: `save_preset`
  собирает полный `presets/.new-<id>`, затем directory swap через `.old-<id>`;
  `cleanup_after_startup` восстанавливает/финализирует прерванный swap и удаляет
  `.new-<id>`, orphan drafts и `.tmp-*`. Unit-тесты симулируют откат, коммит и
  брошенный `.new-<id>`. Критерии, которые ещё **не закрыты**: fault-injection для
  каждого шага swap (после build, после первого/второго rename) и старт после crash на
  Windows; частично созданный **новый** пресет (`save_preset_as`/`duplicate_preset`/
  `import_preset`) не защищён swap; нет fsync родительского каталога. Сохранённый пресет
  не удаляется при ошибке чтения (recovery возвращает `.old-<id>`; `load_preset` не
  удаляет). Статус: **directory swap + recovery реализованы; fault-injection/Windows —
  pending**; crash-consistency не заявляется как полностью проверенная.
- **G9 / G-RENDER-BUDGET — work/samples budget.** Реализовано в `vibe_render::bounds`:
  `MAX_RENDER_WORK = 3_000_000_000` и `validate_work_budget(width, height, supersample,
  layer_count)`; `render` проверяет бюджет после `prepare_layers` и до
  аллокации/растеризации. Критерии: (a) `4096×4096` при `4×` с 8 подготовленными слоями
  допускается — unit-тест **есть**; (b) `16384×16384` при `4×` даже с 1 слоем
  отвергается — unit-тест **есть**; (c) preview и overlay используют один и тот же
  budget/options — по построению (общий `render`); (d) тест времени/отсутствия freeze на
  реальной композиции и Windows runtime — **pending**. Ошибка сейчас:
  `RenderError::InvalidGeometry { field: "work_budget" }`; выделенный вариант —
  follow-up. Статус: **код реализован; timing/Windows и dedicated error variant —
  pending**.
- **G10 / G-REV-FENCE — revision fencing.** Реализовано: `EditorEvent::{Save, SaveAs,
  OverlayDirty}` несут `base_revision`; контроллер отвергает stale payload
  (`check_base_revision`) без мутации draft, ставит ошибку и переопубликовывает
  snapshot; редактор пересинхронизируется. Критерии: unit-тесты helper'а
  `check_base_revision` (совпадающий revision принимается, stale отвергается с
  сообщением) — **есть**; сквозной тест «commit N → controller discard/open → stale N
  приходит → draft не перезаписан» и Windows runtime — **pending**. Статус: **код
  реализован; e2e/Windows pending**.
- **G11 / G-PREFS — EditorPrefs/UI prefs.** Не реализовано: `EditorInput` не содержит
  `editor_prefs`, `EditorEffect::SetEditorPrefs` контроллером не обрабатывается,
  `UiState::new` жёстко ставит `zoom = 4.0`, `show_grid = true`,
  `show_center_guides = true`. Требуется `EditorInput.editor_prefs`, инициализация
  `UiState` из prefs и persist в `AppSettings`; либо явное объявление non-persistent.
  Критерии: изменить zoom/grid/guides → перезапуск → значения восстановлены; невалидные
  prefs не затирают рабочие настройки. Статус: **pending (код отсутствует)**.
- **G12 / G-WIN-MANUAL — manual Windows runtime acceptance.** Полный набор сценариев
  §13 на Windows 10 и 11; результаты фиксируются отдельно с ОС/конфигурацией/
  разрешением. Статус: **pending, не выполнялось** (в этом обновлении документа
  проверки не запускались).

| Gate | Тема | Статус |
|---|---|---|
| G0 | контракты/каркас | approved (contract) |
| G1 | click-through/focus | pending (Windows) |
| G2 | core | pending (run) |
| G3 | render 1:1 | pending (run) |
| G4 | store basic | pending (run) |
| G5 | сквозной сценарий | pending (run) |
| G6 | команды приёмки | pending (run) |
| G7 / G-SI | single-instance до destructive cleanup | code order done; runtime pending |
| G8 / G-STORE-CRASH | crash consistency | swap+recovery done; fault-injection pending |
| G9 / G-RENDER-BUDGET | work/samples budget | code done; timing/Windows + dedicated variant pending |
| G10 / G-REV-FENCE | revision fencing | code done; e2e/Windows pending |
| G11 / G-PREFS | EditorPrefs/UI prefs | pending (code) |
| G12 / G-WIN-MANUAL | manual Windows §13 | pending (run) |

**Синхронизация статуса.** G0 закрывает **контракты** (approved), но не подтверждает
Windows-поведение: пункты §11 со статусом «требует Windows spike» остаются **pending**
до G1 и последующих прогонов. G7–G12 — новые обязательные gates; их статус **pending**
до реализации и/или ручного прогона, кроме отмеченного в тексте: G7 — код порядка
соответствует, G8 — directory swap + recovery реализованы, G9 — work budget реализован
в `vibe_render`, G10 — revision fencing реализован; все они остаются **pending** по
Windows runtime/fault-injection/timing/e2e. Документ не заявляет, что какой-либо gate
пройден.

---

## 10. Architecture rules (проверяемые)

1. Зависимости только к `vibe_core`; циклов нет; `vibe_app` — единственный, кто знает всё.
2. `vibe_core` не импортирует `std::fs`, `windows`, `egui`, `eframe`.
3. `vibe_render` не делает IO и не знает ОС; `render` детерминирован.
4. `vibe_platform_win` не зависит от `vibe_render`/`vibe_editor`/`vibe_store`; не читает
   модель.
5. `vibe_editor` не зависит от `vibe_platform_win`/`vibe_store`; не делает IO.
6. `vibe_store` не знает ОС; корень инжектируется. Атомарна замена **одного файла**
   (tmp + flush/sync + rename). `save_preset` собирает полный replacement-каталог и
   делает directory swap (`.new-<id>`/`.old-<id>`) с recovery на startup; не заявлять
   crash-consistency полностью до fault-injection/Windows (G8).
7. Один рендерер: предпросмотр и оверлей используют один и тот же `AimImage` и одни и те
   же `RenderOptions`; зум/сетка — только представление.
8. Физические пиксели — канон; в модели нет DIP; правило центра/чётности едино.
9. Все персистентные данные версионированы; неизвестная новая версия не перезаписывается;
   ошибка загрузки не повреждает рабочее состояние.
10. Пользовательские данные не приводят к панике; нарушения — типизированные ошибки.
11. Нет игровых интеграций сверх разрешённого; хоткеи управляют только Vibe Aim.
12. Скрытый оверлей и скрытый редактор не держат постоянный цикл отрисовки.
13. Платформа и редактор не общаются напрямую; события — через единый `AppEvent`.
    Controller→editor input/show — только через `EditorBridge` (shared state), не Receiver.
14. `Draft` — authoritative у контроллера; редактор держит только transient mirror
    (не персистит, не источник истины), синхронизируемый по `draft_revision`.
15. Per-monitor DPI aware v2 выставляется до создания окон; все координаты физические.
16. Итоговый буфер ограничен по стороне/байтам **и** по work/samples budget до
    растеризации (`checked_*`); промежуточный supersampled-буфер не выделяется.
17. Закрытие редактора = скрытие; выход только через трей → гарантированное завершение.
18. PNG-ассеты импортируются/заменяются только через `vibe_store`; путь валидируется в store.
19. Ассеты передаются как `Arc<AssetCache>`/`SharedImage`; decode не повторяется на кадр.
20. Broadcast `WM_DISPLAYCHANGE`/`WM_SETTINGCHANGE` принимает top-level окно, не message-only.
21. `vibe_core::events` — только plain data (enum/struct, `PathBuf`/`Preset`/`MonitorId`),
    без OS/UI/IO/поведения; события конструируются в platform/editor/app.
22. Destructive cleanup хранилища выполняется только в primary после single-instance
    guard; `Store::open` non-destructive и не удаляет in-flight файлы. Второй экземпляр
    может открыть Store, но не доходит до cleanup и выходит тихо.
23. Полные `Preset`-payload (`OverlayDirty`/`Save`/`SaveAs`) несут `base_revision`;
    контроллер применяет их только при совпадении с `draft.revision`.
24. `EditorPrefs` (zoom/grid/guides) либо явно связаны с UI и сохраняются, либо явно
    помечены reserved/non-persistent; молчаливого расхождения схемы и UI нет.

---

## 11. Неразрешённые риски и предположения (требуют проверки)

1. **Реальный click-through и фокус.** Комбинация `WS_EX_LAYERED | WS_EX_TRANSPARENT |
   WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` — ожидаемый путь, но фактическое
   поведение зависит от DWM, версии Windows, второго монитора и режима игры. В
   эксклюзивном полноэкранном режиме видимость оверлея не гарантируется (отмечено в
   спецификации). *Статус: требует Windows spike (G1).*
2. **egui + Win32 сосуществование.** `eframe`/`winit` event loop и сырой Win32 message
   loop в одном процессе — главный интеграционный риск. Модель §5.7 — eframe на главном
   потоке, платформа и контроллер на своих потоках. *Статус: требует Windows spike.*
3. **Программное закрытие/скрытие eframe (B7).** `ViewportCommand::Visible(false)` для
   скрытия и `ViewportCommand::Close` для выхода должны реально завершать event loop,
   включая случай скрытого окна. Если `Close` не завершает — fallback
   `std::process::exit(0)` после cleanup (§5.8). *Статус: требует Windows spike.*
4. **Wake Win32 message loop (M3).** `PostMessage` в message-only окно должно
   гарантированно будить цикл; альтернатива — `MsgWaitForMultipleObjects` на event-handle.
   *Статус: требует Windows spike.*
5. **Second-instance активация и порядок (M4).** Именованный mutex + event +
   `MsgWaitForMultipleObjects`; проверить UIPI и сессионные ограничения (`Local\`).
   Порядок: `Store::open` non-destructive и выполняется до guard, destructive cleanup
   (`cleanup_after_startup`) — только после primary guard; второй экземпляр до cleanup
   не доходит. *Статус: код порядка соответствует; Windows runtime (сигнал primary,
   отсутствие leftover-процесса) — требует spike.*
6. **Per-monitor DPI aware v2 + eframe (B6).** `SetProcessDpiAwarenessContext` до окон;
   проверить, что eframe/egui не понижает awareness и `pixels_per_point` даёт
   1 физический пиксель буфера = 1 device-пиксель (без доп. масштаба) на
   100/125/150/200%. *Статус: требует Windows spike.*
7. **Альфа и формат layered-поверхности.** Ожидается premultiplied и порядок байт BGRA
   для layered API, а также определённое представление альфы для текстур egui.
   *Статус: требует проверки в коде/тестах.*
8. **Стоимость буфера.** Для больших мониторов буфер может быть десятки МБ; рендер
   только по изменению и окно размером с прицел (не весь экран) снижают нагрузку.
   Лимиты — §5.3. Замерить память/CPU/GPU (G6).
9. **Стабильность идентификатора монитора (M-6, F4).** `MonitorId` = нормализованный
   `device_name` (session-stable); `rect_px` хранится отдельно (`MonitorInfo` /
   `selected_monitor_rect`) и используется как fallback. `\\.\DISPLAYn` может меняться
   между сессиями/переподключением; риск сохраняется. Устойчивый device path/EDID —
   отдельный dependency budget (windows Devices/CfgMgr32 или SetupAPI), вне v1.
10. **Тайминг смены разрешения/DPI/потери монитора.** Порядок и полнота системных
    событий различаются; нужен явный state machine и повторная проверка.
11. **Конфликт хоткеев и ограничения `RegisterHotKey` (B2).** Не все сочетания
    регистрируются; при неудаче — сохранить прежнее рабочее сочетание и сообщить причину.
12. **Формат экспорта.** Один файл-контейнер vs каталог — открытое решение (§12);
    влияет только на `bundle.rs`.
13. **Toolchain.** Rust/MSVC/Windows SDK ещё не подтверждены; `std::fs::rename`
    (замена существующего файла) и feature-имена `windows` проверить на целевой версии.
14. **Семантика привязки PNG.** `anchor_norm` (доля 0..1) выбрана как стабильная при
    замене картинки; подтвердить UX выбора точки привязки.
15. **Broadcast vs message-only (M-5).** `WM_DISPLAYCHANGE`/`WM_SETTINGCHANGE` —
    broadcast; message-only окно их не получает. Нужно подтвердить, что top-level окно
    оверлея (или скрытое top-level окно) реально принимает их на Win10/11.
    *Статус: требует Windows spike.*
16. **Округление размещения на нечётных W/H.** Задокументированное ограничение, не
    дефект: буфер идентичен, физическое окно может сместиться на ≤0.5 px. Проверяется
    визуально/тестом размещения; не блокирует.
17. **File dialogs (F1).** Модальные `GetOpenFileNameW`/`GetSaveFileNameW` (feature
    `Win32_UI_Controls_Dialogs`) на platform thread с owner top-level HWND; не должны
    блокировать controller `AppEvent` loop; проверить topmost/no-activate, отмену и
    отсутствие дедлока. *Статус: требует Windows spike.*
18. **eframe creation hook / EditorBridge init.** API eframe 0.38 зафиксирован в G0:
    `app_creator` получает `CreationContext` (`cc.egui_ctx`), создаёт `EditorBridge`,
    передаёт клон контроллеру и возвращает `EditorApp` (`eframe::App::logic`/`ui`);
    скрытый старт — `run_native` + `ViewportBuilder::with_visible(false)`. Форма API
    зафиксирована и может быть уже подтверждена компиляцией G0; **Windows runtime**
    (реальный скрытый старт, показ по `publish`, `ViewportCommand::Visible`/`Close`)
    остаётся spike. *Статус: API — форма зафиксирована (compilation check может быть уже
    пройден); runtime — требует Windows spike.*
19. **Crash consistency хранилища.** `save_preset` использует whole-directory build
    (`presets/.new-<id>`) + swap через `presets/.old-<id>`; `cleanup_after_startup`
    восстанавливает прерванный swap (rollback к `.old-<id>` или финализация) и удаляет
    `.new-<id>`. Остаточные gap'ы: fault-injection по всем crash-точкам не выполнен;
    создание нового пресета (`save_preset_as`/`duplicate_preset`/`import_preset`) пишет в
    финальный каталог без swap; нет fsync родительского каталога. Gate `G8`; Windows —
    pending.
20. **Render work budget / freeze.** Финальный буфер ограничен (≤16384 side, ≤256 MiB),
    а work/samples budget реализован в `vibe_render` (`MAX_RENDER_WORK = 3_000_000_000`,
    `validate_work_budget` после `prepare_layers`). Остаётся подтвердить отсутствие freeze
    на реальной композиции/Windows и решить, нужен ли отдельный `RenderError`-вариант;
    gate `G9`.
21. **Stale full-preset overwrite.** Реализован revision fencing: `OverlayDirty`/`Save`/
    `SaveAs` несут `base_revision`, контроллер отвергает stale без мутации draft.
    Остаётся сквозной/Windows прогон; gate `G10`.
22. **EditorPrefs не связаны с UI.** Схема хранит zoom/grid/guides, но `UiState` их не
    читает и не сохраняет; поведение расходится с `AppSettings`. Нужна проводка или
    явная пометка reserved; gate `G11`.

Пункты 1–6, 15 и 17 — Windows spike, блокирующие подтверждённую реализацию;
закрываются ранним spike и gate G1. Пункт 18 — форма API зафиксирована (может быть уже
подтверждена компиляцией G0), Windows runtime остаётся spike. Пункты 7–14 и 16 —
уточнения/ограничения, не меняющие контракты. Пункты 19–22 — gates: 19 частично
реализован (directory swap + recovery, но fault-injection/Windows pending), 20–21
реализованы в коде (остаются timing/e2e/Windows прогоны), 22 остаётся не закрытым.

---

## 12. Открытые решения и вопросы

- **Экспорт решён в коде:** один файл-контейнер `VAIM` (magic + format version +
  manifest + asset sections); импорт дополнительно принимает каталог
  `manifest.json`/`preset.json` + `assets/`. Осталось подтвердить на Windows.
- **Backend редактора:** в коде выбран `eframe`; альтернативный Win32+egui не
  реализуется. Windows runtime (скрытый старт/показ/закрытие) — spike §11.
- **Альфа для egui:** предпросмотр загружает premultiplied RGBA как
  `ColorImage::from_rgba_premultiplied`; визуально подтвердить на Windows.
- **Ручной сдвиг прицела от центра:** не входит в v1; в модели оставлено место.
- **MonitorId v1 решён (F4):** `MonitorId` = нормализованный `device_name`
  (session-stable); `rect_px` хранится отдельно и используется как fallback. Устойчивый
  device path/EDID отложен, не входит в v1.
- **Файловые диалоги (F1) решены:** `GetOpenFileNameW`/`GetSaveFileNameW` в platform
  (feature `Win32_UI_Controls_Dialogs`), owner top-level HWND, modal на platform thread;
  `rfd` не добавляем. Детали/дедлок — spike §11.
- **Wake/second-instance:** message-only окно + `PostMessage` vs
  `MsgWaitForMultipleObjects` — spike G1. Порядок: guard до destructive cleanup
  (`Store::open` non-destructive) — §5.8, gate `G-SI`.
- **Work budget:** реализован в `vibe_render` как `MAX_RENDER_WORK = 3_000_000_000` и
  `validate_work_budget`; превышение возвращается как
  `RenderError::InvalidGeometry { field: "work_budget" }`. Выделенный вариант ошибки и
  вынос в `vibe_core` — follow-up; подтвердить timing/Windows (G9).
- **Crash consistency:** реализован whole-directory build + swap (`presets/.new-<id>` →
  `presets/<id>`, previous в `.old-<id>`) с recovery на startup. Открытые остатки:
  fault-injection по всем crash-точкам, защита создания нового пресета и fsync
  родительского каталога (G8).

---

## 13. Manual Windows runtime acceptance (final)

Финальная приёмка выполняется вручную на Windows 10 и Windows 11. Для каждого прогона
фиксируются: версия ОС/build, конфигурация, разрешение и DPI, число/раскладка мониторов,
режим окна игры. **В этом документе результаты не заявляются**; все строки — `pending`,
пока не приложен отдельный отчёт.

| ID | Сценарий | Ожидаемый результат | Статус |
|---|---|---|---|
| W1 | Первый запуск | Оверлей виден, трей есть, редактор скрыт до hotkey; нет постоянной перерисовки | pending |
| W2 | Второй запуск при работающем primary | Второй процесс завершается, первый получает `SecondInstanceLaunched` и открывает редактор | pending |
| W3 | Второй запуск при активном unsaved draft primary | Draft и `.tmp-*` primary **не** удалены (destructive cleanup только после primary guard, `Store::open` non-destructive, G-SI) | pending |
| W4 | Single-instance в разных сессиях (`Local\`) | По одному экземпляру на сессию; межсессионные ограничения понятны | pending |
| W5 | Click-through/focus поверх windowed и borderless | Клики проходят, фокус не захватывается, Alt+Tab работает | pending |
| W6 | Exclusive fullscreen | Видимость оверлея соответствует документированному ограничению (может быть скрыт) | pending |
| W7 | Hotkeys open/toggle + конфликт | Редактор/оверлей переключаются; конфликт сохраняет прежнее сочетание и объясняет причину; трей — fallback | pending |
| W8 | Редактор: правка одного луча | Остальные лучи/центр/PNG не меняются; 1:1 предпросмотр совпадает с оверлеем; grid/zoom не в буфере | pending |
| W9 | PNG add/replace/anchor | Метаданные (`size_px`/`anchor_norm`/`position_px`/`rotation_deg`) сохраняются; PNG 4096 проходит лимиты | pending |
| W10 | Save → restart | Восстанавливаются последний пресет, монитор, видимость, хоткеи | pending |
| W11 | Export → import на чистой копии после удаления исходного PNG | Бандл самодостаточен; импорт создаёт новый пресет | pending |
| W12 | Битый/огромный/новая версия файла | Ошибка с причиной; рабочие настройки/пресет не перезаписываются | pending |
| W13 | Unsaved changes: open/new/close | Save/Discard/Cancel работают; без обхода диалога | pending |
| W14 | Смена разрешения, DPI 100/125/150/200%, второй монитор, отключение/возврат | Центр пересчитывается; потерянный монитор скрывает оверлей; возврат/выбор восстанавливает | pending |
| W15 | Per-monitor DPI v2 | 1 пиксель буфера = 1 device-пиксель; нет двойного масштабирования | pending |
| W16 | Закрытие редактора и выход из трея | Закрытие = скрытие; выход убирает оверлей/трей, не оставляет процесс | pending |
| W17 | Большая композиция/PNG 4096 при 4× | Рендер завершается без freeze в пределах work budget; слишком большая работа отвергается сообщением (G9) | pending |
| W18 | Crash во время save → restart | После прерванного directory swap загружается предыдущий целый каталог (`.old-<id>` восстановлен) или завершённый новый; `.new-<id>` удалён (G8) | pending |
| W19 | EditorPrefs: zoom/grid/guides → restart | Значения восстановлены; невалидные prefs не затирают настройки (G11) | pending |
| W20 | File dialogs open/save/cancel | Нет дедлока, диалог поверх, controller `AppEvent` loop не блокируется | pending |
| W21 | Stale full-preset commit | После discard/open/save старый commit не перезаписывает новый draft (G10) | pending |
| W22 | Ресурсы: редактор закрыт/открыт | Записаны CPU/working set/GPU; статический оверлей не перерисовывается постоянно | pending |

---

## Review resolution

Статус: контракты G0 **approved**; реализация присутствует в workspace. Windows
runtime, fault-injection G8, G11–G12 и ручная приёмка §13 — **pending**; G7/G8 имеют
реализованный код порядка/swap, G9/G10 — реализованный код budget/fencing, но ни один
gate не считается пройденным до прогонов. Это не утверждение, что блокеры «сняты». В
этом обновлении документа сборка/тесты не запускались; результаты не заявляются.
Правки — только в этом файле.

### Раунд 1 (B1–B7, M1–M5, M8–M10)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| B1 | Нет выбора монитора в `EditorInput`/`EditorEffect` | §5.2, §5.6, §5.7 | `MonitorId`/`MonitorInfo` в `vibe_core`; `EditorInput.monitors/selected_monitor`; `EditorEffect::SelectMonitor` |
| B2 | Хоткеи не настраивались | §5.4, §5.6, §5.7 | `HotkeyConfig` в `AppSettings`; `PlatformCommand::SetHotkeys`; `EditorEffect::SetHotkeys`; конфликт → прежнее сочетание |
| B3 | Нет open preset и unsaved save/discard | §5.7, §5.8 | `EditorEffect::OpenPreset`/`DiscardChanges`; `PendingAction` + Save/Discard/Cancel |
| B4 | Пустая композиция и render bounds не определены | §5.3, §5.5 | `elements.len() = 0..=256`; `render_bounds`; пусто → `1×1`, `origin_offset=(-0.5,-0.5)` |
| B5 | Волны без замороженных сигнатур/порядка | §8, §9 | Волна 0 замораживает компилируемые сигнатуры; жёсткий порядок; ownership/gates |
| B6 | DPI awareness не до окон | §2, §5.1, §5.6, §5.8 | Per-monitor v2 до окон/eframe; физические координаты; `WM_DPICHANGED` |
| B7 | Close editor vs tray exit | §5.7, §5.8 | Close → hide; TrayQuit → `QuitRequested` → `Close`+`Shutdown`+join+`exit` fallback |
| M1 | Нет hard limits до аллокации | §5.3, §5.5 | `checked_*`; сторона ≤16384; ≤256 MiB; проверка до `Vec::with_capacity` |
| M2 | Владелец draft и payload `OverlayDirty` | §5.7, §5.8 | Контроллер владеет `Draft`; `OverlayDirty(Preset)` несёт пресет |
| M3 | Message loop не будился | §5.6 | `WakeHandle` + message-only окно + `WM_APP_WAKE`; `wake()` после send |
| M4 | Second-instance сигнал не определён | §5.6 | Mutex + event + `SetEvent`/`MsgWaitForMultipleObjects` → `SecondInstanceLaunched` |
| M5 | Два механизма событий | §5.8 | Единый `AppEvent { Platform, Editor, QuitRequested }` |
| M8 | `AppSettings` не определён | §5.4 | Полная схема: пресет, монитор+fallback, видимость, хоткеи, editor prefs |
| M9 | Семантика альфы обводки | §5.2 | `Stroke.opacity`; alpha = `color.a/255*opacity`; обводка поверх заливки |
| M10 | Нет валидации `ImageBeam` | §5.3, §5.5 | поля/диапазоны в core; существование `AssetId` — render/store/controller |
| — | Preview cache | §5.7 | Предпросмотр по `local_revision`; оверлей по `draft_revision` (+ supersample, monitor) |
| — | Ошибка координат чётных размеров | §5.1 | Геометрический центр; на нечётных округление ≤0.5 px |
| — | Битые ссылки §13 | §5.4, §11 | Заменены на §12 |

### Раунд 2 (M-1 … M-11)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| M-1 | PNG asset add/replace, отличие от импорта пресета, путь через store, сохранение метаданных | §5.4, §5.7 | F1 уточняет transport: `PickPng`/`FilePicked`; store `*_from_path` валидирует путь; replace сохраняет `size_px`/`anchor_norm`/`position_px`/`rotation_deg` |
| M-2 | Конфликт каналов `PlatformHandle.events` | §5.6, §5.8 | `Platform::start(cfg, Sender<AppEvent>)`; `PlatformHandle` без `Receiver`; единственный `Receiver<AppEvent>` у контроллера |
| M-3 | Математика чётных/нечётных W/H | §5.1 | Геометрический центр; на нечётных округление ≤0.5 px; одинаковый буфер, точная центровка не заявляется |
| M-4 | Проверка `AssetId` не в core | §5.3, §5.5 | core — только диапазоны; существование — render/store/controller |
| M-5 | Broadcast не в message-only | §5.6, §11 | top-level окно принимает `WM_DISPLAYCHANGE`/`WM_SETTINGCHANGE`; message-only только wake; spike |
| M-6 | MonitorId устойчивость | §5.6, §11, §12 | F4 уточняет: `MonitorId` = `device_name` (session-stable), rect отдельно; device path/EDID отложен |
| M-7 | Порядок verification editor-preview | §8, §9 | T4 параллельно, G3 после T3; 1:1 не заявляется до интеграции |
| M-8 | Копирование decode на кадр | §5.3, §5.7 | `Arc<AssetCache>`/`SharedImage`, decode один раз |
| M-9 | UI-local edit state/debounce | §5.7 | `UiState`, commit/debounce, игнор эха активного поля |
| M-10 | PNG/export незасохранённого draft, rename | §5.4, §5.7 | staging/discard, request-only `ExportPreset` (Раунд 5), `RenamePreset` |
| M-11 | Review resolution не должен заявлять снятие блокеров | этот раздел | Статус: G0-контракты approved, Windows spike pending (Раунд 6) |

### Раунд 3 (F1–F8)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| F1 | PNG file-picker не в замороженном контракте | §5.4, §5.6, §5.7, §5.8 | `PngIntent`; Раунд 5 обобщает до `PickFile`/`FilePicked`; editor `PickPng`; store import; spike §11 |
| F2 | Controller Draft vs editor mirror; правило 14 | §5.7, §5.8, §10 | authoritative Draft vs transient mirror; rule 14 переписано |
| F3 | Transport `EditorInput`/`show_requested` | §5.7, §5.8 | `EditorBridge { Arc<RwLock<Option<Arc<EditorInput>>>>, AtomicBool }`; Раунд 6: `snapshot -> Option`; poisoning `into_inner`; no Receiver/frame block |
| F4 | MonitorId semantics | §5.6, §11, §12 | `MonitorId` = `device_name` (session-stable); rect отдельно; `DisplaysChanged` vs `MonitorLost` |
| F5 | SaveAs vs Rename, staging merge, collision | §5.4, §5.7 | `allocate_preset_id`, `save_preset_as`, `rename_preset`; merge staging; suffix collision |
| F6 | §3 ссылка на §8 | §3 | `см. §8` |
| F7 | Golden test toolchain scope | §6 | Windows MSVC target, headless, fixed set, no cross-platform byte claim |
| F8 | core events plain-data rule | §10 | rule 21 |

### Раунд 4 (финальные)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| R1 | §7 нет feature диалога | §7, §5.6, §9 | `Win32_UI_Controls_Dialogs`; Раунд 5 расширяет до `GetOpenFileNameW`/`GetSaveFileNameW` |
| R2 | `vibe_app` звал `egui` без dep | §5.7, §5.8, §7 | `EditorBridge::publish` инкапсулирует `request_repaint`; `vibe_app` без `egui`, добавлен `eframe` |
| R3 | EditorBridge ownership | §3, §5.7 | `vibe_editor::bridge`; сейчас inline `pub mod bridge` в `src/lib.rs` (Раунд 7/S3); app только публичный API, без обратной зависимости |
| R4 | duplicate_preset assets | §5.4 | копирует assets в новый preset dir |
| R5 | anchor_norm UI | §5.7 | клик по PNG → `anchor_norm` |
| R6 | redundant pending ElementId | §5.7 | `PngIntent`/`FilePicked` уже несут id |

### Раунд 5 (generic file dialog)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| D1 | ImportPreset/Export требуют picker, Platform покрывал только PNG | §5.6, §5.7, §5.8 | `FileDialogRequest`; `PlatformCommand::PickFile`; `PlatformEvent::FilePicked{path,request}`; request-only effects |
| D2 | open/save API + features | §7, §5.6, §9 | `GetOpenFileNameW`/`GetSaveFileNameW`, `Win32_UI_Controls_Dialogs`; G0 |
| D3 | controller не блокируется | §5.6, §5.8 | modal на platform thread, ответ событием; dispatch by request |
| D4 | eframe/EditorBridge init order | §5.7, §5.8, §11 | bridge/controller после creation hook; точный API — spike |
| D5 | PNG metadata preserved | §5.7, §5.4 | replace сохраняет `size_px`/`anchor_norm`/`position_px`/`rotation_deg` |

### Раунд 6 (G0 follow-up)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| P1 | `PlatformHandle` без shutdown/join и жизненного цикла | §5.6, §5.8, §9 | `request_shutdown()` (идемпотентно) + timed `join` через completion-канал (`done.recv_timeout`), не блокирующий `std::thread::join`; `is_finished()` polling; поток завершается только после `Shutdown`; владелец handle; G0 |
| P2 | Нет точной границы `EditorApp`/eframe creation | §5.7, §5.8, §9, §11 | G0 API: `app_creator`/`CreationContext.egui_ctx` → `EditorBridge` → `EditorApp` (`eframe::App::logic`/`ui`), `EditorApp` владеет клоном bridge; `run_native` + `ViewportBuilder::with_visible(false)`; API — форма зафиксирована (может быть уже подтверждена компиляцией), runtime — spike (п.18) |
| P3 | `snapshot` небезопасен/окно видно до publish | §5.7, §5.8 | `snapshot -> Option<Arc<EditorInput>>` (`None` до publish); `show=false`, окно скрыто до `publish`; G0 |
| P4 | Нет общей геометрии core для renderer | §5.3, §9 | `vibe_core::geometry` (`element_bounds`/`center_bounds`/`preset_bounds`/`align_bounds`); владение core, render только вызывает |
| P5 | Лимиты `validate_render_limits` не контракт | §5.3, §9 | константы `MAX_SIDE_PX`/`MAX_BUFFER_BYTES`/`MAX_SUPERSAMPLE`; проверка до аллокации, `checked_*`, промежуточный буфер |
| P6 | §7 утверждал отсутствие `image`/`uuid`/`bytemuck` | §7 | запрет только для прямых deps; транзитивные допустимы; lock не утверждается пустым |
| P7 | G0/gates не отражали уточнения | §9 | G0 перечисляет lifecycle, bridge Option, EditorApp boundary, helpers/limits, deps; статус approved / spike pending |

### Раунд 7 (сверка с G0 source)

| ID | Проблема | Где | Как адресовано |
|---|---|---|---|
| S1 | `PlatformHandle` в документе расходился с реализуемым timed join | §5.6, §5.8, §9 | `request_shutdown` (идемпотентно), `is_finished`, timed `join` через completion-канал (`done.recv_timeout`) + `thread.join()` после сигнала; G0-stub приводится отдельной правкой |
| S2 | eframe API в документе был «spike», в G0 уже выбран | §5.7, §5.8, §9, §11 | `eframe::App::logic`/`ui`, `app_creator`/`CreationContext.egui_ctx`, `run_native`, `ViewportBuilder::with_visible(false)`; `EditorApp` владеет клоном bridge |
| S3 | `src/bridge.rs` предполагался, в G0 — inline-модуль | §3, §5.7 | `pub mod bridge` inline в `src/lib.rs`; отдельный файл — на усмотрение T4 |
| S4 | `take_show` мог показывать окно без запроса | §5.7 | `take_show()` → `ViewportCommand::Visible(true)` только при `true` (после `publish`) |

### Раунд 8 (сверка с текущей реализацией, 2026-12-05; статусы сверены 2026-12-06)

| ID | Проблема | Где | Как адресовано / статус |
|---|---|---|---|
| T1 | Startup: второй экземпляр мог выполнить `Store::open` cleanup до single-instance | §5.8, §9, §10, §11 | **Исправлено в source:** `Store::open` non-destructive; destructive `cleanup_after_startup` — только после primary guard; второй экземпляр выходит на platform start до cleanup. Gate `G-SI`: код порядка соответствует; Windows runtime pending; optional preflight API не реализован |
| T2 | Хранилище заявляло слишком сильную атомарность | §5.4, §9, §10, §11 | **Реализовано:** whole-directory build (`presets/.new-<id>`) + swap через `.old-<id>`, recovery на startup, unit-тесты rollback/commit/abandoned. Остаточные gap'ы: fault-injection, new-preset creation без swap, parent fsync; gate `G8`, Windows pending |
| T3 | Renderer: нет work/samples budget, фантомный intermediate в `validate_render_limits` | §5.3, §9, §10, §11 | **Реализовано в `vibe_render`:** per-sample loops без intermediate; `MAX_RENDER_WORK = 3_000_000_000` и `validate_work_budget` (после `prepare_layers`, до аллокации). Unit-тесты: `4096×4096@4×` с 8 слоями допускается, `16384×16384@4×` с 1 слоем отвергается. Ошибка — `InvalidGeometry { field: "work_budget" }`; dedicated variant — follow-up. Gate `G9`: код есть, timing/Windows pending |
| T4 | Полный `Preset` без `base_revision` мог перезаписать новый draft | §5.7, §5.8, §9, §10, §11 | **Реализовано:** `EditorEvent::{Save, SaveAs, OverlayDirty}` несут `base_revision`; `vibe_app::controller` отвергает stale через `check_base_revision` без мутации draft. Unit-тесты helper'а есть; сквозной/Windows прогон — pending. Gate `G10` |
| T5 | `EditorPrefs` в схеме не связаны с UI | §5.4, §5.7, §5.8, §9, §10, §11 | **Не реализовано:** `EditorInput` без `editor_prefs`, `SetEditorPrefs` не обрабатывается, `UiState::new` ставит `zoom=4.0`/`show_grid=true`/`show_center_guides=true`. Требуются `EditorInput.editor_prefs` + `SetEditorPrefs` или явный reserved; gate `G11` |
| T6 | Startup order в документе не совпадал с кодом | §5.8, §9 | Записан фактический порядок: DPI → `Store::open` (non-destructive) → `load_settings` → platform start (acquire) → `cleanup_after_startup` → controller → eframe; second exits на platform start; gate `G-SI` |
| T7 | Не было финального manual Windows acceptance | §13, §9 | Перечень W1–W22 со статусом `pending`; gate `G12` |

**Статус после раунда 8 (сверено с source 2026-12-06):** G0-контракты остаются
approved. G7 — код порядка соответствует, G8 — directory swap + recovery реализованы;
оба остаются **pending** по Windows runtime/fault-injection. G9 — work budget
реализован в `vibe_render` (timing/Windows и dedicated error variant pending); G10 —
revision fencing реализован (e2e/Windows pending). G11–G12 и §13 — **pending**. В этом
обновлении документа сборка/тесты не запускались; никакие результаты не заявляются.

**Не подтверждено и остаётся Windows spike (см. §11):** click-through/фокус, eframe/Win32,
программное закрытие/скрытие eframe, wake, second-instance, per-monitor DPI v2 с eframe,
layered BGRA, broadcast vs message-only, file dialogs. Форма eframe 0.38 API
(`logic`/`ui`, `app_creator`, `run_native`, `ViewportBuilder::with_visible(false)`)
зафиксирована и может быть уже подтверждена компиляцией G0; Windows runtime по-прежнему
spike. `MonitorId` устойчивость отложена; округление на нечётных W/H — документированное
ограничение, не дефект. Дополнительно pending: `G-SI` (Windows runtime),
`G-STORE-CRASH` (fault-injection), `G-RENDER-BUDGET` (timing/Windows, dedicated variant),
`G-REV-FENCE` (e2e/Windows), `G-PREFS`, `G-WIN-MANUAL` (§13). Контракты G0 при этом
**approved**; перечисленное выше — **pending** до завершения прогонов/правок.
