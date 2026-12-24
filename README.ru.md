<div align="center">

<img src="docs/icon.png" width="96" alt="Иконка GearBar">

# GearBar

**Заряд беспроводных устройств прямо на панели задач Windows.**

Гарнитуры, мыши, клавиатуры, геймпады и наушники: уровень заряда всех устройств с первого взгляда,
без фирменных программ в фоне.

[![CI](https://img.shields.io/github/actions/workflow/status/vdgmstd/Gearbar/ci.yml?branch=master&label=CI&logo=github)](https://github.com/vdgmstd/Gearbar/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/actions/workflow/status/vdgmstd/Gearbar/release.yml?label=release%20build&logo=github)](https://github.com/vdgmstd/Gearbar/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/vdgmstd/Gearbar?label=latest&color=2ea44f)](https://github.com/vdgmstd/Gearbar/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/vdgmstd/Gearbar/total?color=2ea44f)](https://github.com/vdgmstd/Gearbar/releases)
<br>
[![Windows 10 | 11](https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0078D6?logo=windows&logoColor=white)](#установка)
[![Rust 1.100+](https://img.shields.io/badge/Rust-1.100%2B-B7410E?logo=rust&logoColor=white)](rust-toolchain.toml)
[![Clippy](https://img.shields.io/badge/lint-clippy%20%E2%9C%93-B7410E?logo=rust&logoColor=white)](#сборка-из-исходников)
[![Conventional Commits](https://img.shields.io/badge/commits-conventional-FE5196?logo=conventionalcommits&logoColor=white)](https://www.conventionalcommits.org)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[English](README.md) · **Русский**

<br>

<img src="docs/screenshots/taskbar.png" alt="Виджет GearBar на панели задач Windows">

<br><br>

<img src="docs/screenshots/flyout-dark.png" width="400" alt="Панель GearBar, тёмная тема">
&nbsp;&nbsp;
<img src="docs/screenshots/flyout-light.png" width="400" alt="Панель GearBar, светлая тема">

<sub>Скриншоты сделаны с английским интерфейсом; при русском языке Windows GearBar сам переключается на русский.</sub>

</div>

---

## Содержание

- [Возможности](#возможности)
- [Установка](#установка)
- [Использование](#использование)
- [Поддерживаемые устройства](#поддерживаемые-устройства)
- [Решение проблем](#решение-проблем)
- [Конфиденциальность](#конфиденциальность)
- [Сборка из исходников](#сборка-из-исходников)
- [Лицензия](#лицензия)

## Возможности

| | |
|---|---|
| 🔋 **Виджет на панели задач** | Батарейка каждого устройства рядом с треем: значок, проценты или и то и другое, с молнией при зарядке и цветом по уровню. Слева или справа, отдельно для каждого монитора. |
| 🪟 **Нативная панель** | Панель в стиле Windows 11 (Fluent / акрил), светлая и тёмная. Устройства сгруппированы: *Звук*, *Мыши и клавиатуры*, *Игровые контроллеры*. |
| ⏱️ **Оставшееся время** | Прогноз работы и зарядки по собственной истории разряда каждого устройства. |
| 📈 **История заряда** | Графики за день / неделю / месяц для каждого устройства, хранятся локально. |
| 🔔 **Уведомления о разряде** | Одно уведомление Windows за цикл разряда на 5, 10, 15, 20 или 25 %. |
| 🎧 **Управление звуком** | Выключение наушников и микрофона для каждого устройства, разрешение или запрет в Windows. *Исправить качество звука Bluetooth* оставляет Bluetooth-наушники в режиме стерео вместо гарнитуры. |
| 🖱️ **Настройки мыши** | *Скорость указателя* и *Повышенная точность указателя* прямо под мышью. |
| 💡 **Освещение** | Выключатель, яркость, любой цвет, дыхание, радуга и сцены вроде северного сияния или костра для клавиатур, мышей, материнских плат, корпусных вентиляторов и хабов: по одному или сразу для всех, без фирменных программ. [Какие устройства](#освещение). |
| ✏️ **Под себя** | Переименование, выбор иконки, скрытие с панели задач, перетаскивание для сортировки, объединение двух подключений одного устройства. |
| 🧩 **Около 100 драйверов** | Чтение по HID, Bluetooth LE и XInput: Logitech, Razer, SteelSeries, HyperX, Corsair, ASUS ROG, Sony, AirPods, Keychron и многие другие, плюс универсальный режим. |
| ➕ **Добавить устройство** | Пошаговый мастер, который находит отчёт о заряде у неизвестного устройства. |
| 🔄 **Автообновление** | Новые версии скачиваются с GitHub, проверяются и ставятся, когда ничему не мешают. Можно перейти на обновление по кнопке или отключить. |
| 🌍 **22 языка** | Язык берётся из Windows; можно добавить свой перевод. |
| 🪶 **Лёгкий** | Один exe-файл ~2,5 МБ на Rust. Без рантаймов, служб и телеметрии. |

## Установка

1. Откройте [**последний релиз**](https://github.com/vdgmstd/Gearbar/releases/latest).
2. Скачайте один из файлов:
   - **`GearBar-Setup.exe`** — установщик. Ставит программу для текущего пользователя в
     `%LOCALAPPDATA%\Programs\GearBar` (без прав администратора), добавляет ярлык в меню «Пуск» и включает автозапуск.
   - **`GearBar.exe`** — портативная версия, запускается из любой папки.
3. Запустите GearBar — виджет появится рядом с треем.

> [!NOTE]
> Файлы пока не подписаны сертификатом, поэтому SmartScreen может показать *«Система Windows защитила ваш компьютер»*.
> Нажмите **Подробнее → Выполнить в любом случае**. Файлы можно сверить с `SHA256.txt` из того же релиза:
>
> ```powershell
> Get-FileHash .\GearBar-Setup.exe -Algorithm SHA256
> ```

**Требования:** Windows 10 или 11 (x64). Фирменные программы производителей не нужны — GearBar общается с устройствами напрямую.

## Использование

### Виджет на панели задач

<img src="docs/screenshots/hover-card.png" width="380" align="right" alt="Карточка при наведении">

- **Наведите** курсор на батарейку — появится карточка с названием, состоянием и точным зарядом.
- **Щёлкните** по виджету (левой или правой кнопкой), чтобы открыть панель.
- **Перетаскивайте** устройства на виджете, чтобы поменять порядок.
- Сторону от трея для каждого монитора можно выбрать в *Параметры → Панель задач*.

<br clear="right">

### Панель устройств

<img src="docs/screenshots/flyout-controller.png" width="360" align="right" alt="Панель с геймпадом">

В строке устройства — иконка, название, состояние (*Заряжается*, *От батареи*, *Низкий заряд*, *в спящем режиме*) и батарейка. Кнопки рядом:

| Кнопка | Что делает |
|---|---|
| ⌄ | Раскрывает устройство: кнопки звука, настройки мыши, *Выключить* / *Удалить* для Bluetooth-геймпадов |
| ✏️ | Переименовать устройство и выбрать иконку |
| 👁 | Показать или скрыть устройство на виджете |
| Строка | Щелчок по самому устройству открывает историю заряда (день / неделя / месяц) |

Внизу панели:

- **Обновить устройства** — опросить все устройства сейчас.
- **Добавить устройство** — мастер для неподдерживаемого устройства (см. ниже).
- **Параметры** — окно настроек.
- **📌 Закрепить** — панель не закрывается, пока вы работаете.

**Освещение** — список подсветки, которой умеет управлять GearBar. Переключатель включает и выключает её, клик по строке
открывает яркость, цвета и эффекты. *Вся подсветка* меняет всё сразу. GearBar запоминает выбор и возвращает его после
перезагрузки, сна и переподключения; подсветку, которую вы не меняли, он не трогает.

*Сцены* и *Волна* — одна картина на всю подсветку: комета вылетает с клавиатуры, проходит через мышь и гаснет в корпусе.
*Небо* меняется вместе со временем суток, *Батарея* показывает самый низкий заряд ваших устройств. Рисует их сам GearBar,
поэтому движутся они, только пока он запущен; после закрытия остаётся один из их цветов. Работают на устройствах Razer и
на всём, что поддерживает динамическое освещение Windows. Фирменная программа того же устройства, например Razer Synapse,
может мешать.

В разделе *Отключённые* хранится последний известный заряд выключенных устройств.

<br clear="right">

### Параметры

<img src="docs/screenshots/settings.png" width="360" align="right" alt="Окно параметров">

| Раздел | Настройки |
|---|---|
| **Панель задач** | Показывать на панели задач · вид виджета (*Значок*, *Проценты*, *Значок и проценты*) · показывать отключённые устройства · сколько устройств оставлять, когда все отключены · положение на каждом мониторе |
| **Оформление** | Светлая / тёмная тема · язык (*Как в Windows*) |
| **Уведомления** | Порог низкого заряда: 5 / 10 / 15 / 20 / 25 % |
| **Bluetooth** | *Исправить качество звука Bluetooth* |
| **Резервная копия** | Сохранить копию · восстановить из копии · папка с автоматическими копиями |
| **Система** | Запускать при входе в систему · обновления (искать самому, ставить самому, проверить сейчас) · *Отчёт об устройствах для поддержки* · выход |

<br clear="right">

### Резервная копия и восстановление

*Параметры → Резервная копия → Сохранить копию* записывает в один файл JSON ваши устройства (имена, значки, порядок,
подсветку, добавленные вручную устройства, последний заряд), все настройки, историю заряда, ваши языковые файлы, а также
скорость и точность указателя Windows.

*Восстановить из копии* проверяет файл, спрашивает подтверждение и применяет его без перезапуска, в том числе на другом
компьютере. Подсветка, которой в копии нет, остаётся как есть, а история заряда из копии добавляется к имеющейся. Имена
устройств и мониторов хранятся в копии открытым текстом.

Перед восстановлением и перед обновлением GearBar сам сохраняет копию и хранит пять последних; их показывает
*Открыть папку*.

### Добавление неизвестного устройства

<img src="docs/screenshots/icon-picker.png" width="300" align="right" alt="Выбор иконки">

Если вашего устройства нет в списке, нажмите **Добавить устройство** на панели. GearBar попросит отключить и снова
подключить приёмник, найдёт отчёт о заряде и добавит устройство.

Если не получилось, откройте **Параметры → Отчёт об устройствах для поддержки** и вставьте его в
[новый issue](https://github.com/vdgmstd/Gearbar/issues/new). В отчёте — подключённые HID-устройства
(названия, VID / PID, размеры отчётов) и 10-секундная пассивная запись их служебных отчётов; устройствам ничего
не отправляется.

<br clear="right">

### Языки

В GearBar встроено 22 языка: Čeština, Deutsch, English, Español, Français, Bahasa Indonesia, Italiano, Magyar,
Nederlands, Polski, Português (Brasil), Română, Svenska, Tiếng Việt, Türkçe, Русский, Українська, ไทย, 日本語,
한국어, 简体中文 и 繁體中文.

Чтобы добавить или поправить перевод, скопируйте [`lang/en.txt`](lang/en.txt), переведите правую часть каждой строки
и положите файл в `%LOCALAPPDATA%\GearBar\Languages`. Файл с тем же `@code`, что у встроенного языка, переопределяет его.
Pull request'ы с новыми языками приветствуются.

### Командная строка

| Команда | Описание |
|---|---|
| `GearBar.exe` | Запустить GearBar (или открыть панель уже запущенного экземпляра) |
| `GearBar.exe --scan` | Вывести в консоль все найденные устройства с зарядом и способом подключения |
| `GearBar.exe --demo` | Запуск с демонстрационными устройствами, настройки не сохраняются |
| `GearBar.exe --languages` | Список встроенных языков |
| `GearBar.exe --exit` | Закрыть запущенный экземпляр |

### Где хранятся данные

Всё остаётся на вашем компьютере: история заряда, последние показания, добавленные вручную устройства, языковые файлы и
автоматические копии (`backups`) — в `%LOCALAPPDATA%\GearBar`, настройки — в реестре, раздел
`HKEY_CURRENT_USER\Software\GearBar`. Удаление через *Параметры Windows → Приложения* удаляет программу; чтобы удалить и
данные, сотрите эту папку и этот раздел.

## Поддерживаемые устройства

GearBar читает устройства напрямую: через 2,4 ГГц-приёмники, USB-кабель, Bluetooth и XInput.
В таблице — семейства с отдельными драйверами; подробные заметки по моделям — в
[DEVICE-COVERAGE.md](DEVICE-COVERAGE.md).

| | Бренд | Модели |
|:---:|---|---|
| 🎧 | **Logitech / ASTRO** | G435 · G321 · G533 · G535 · G735 · G930 · PRO X Wireless · PRO X 2 LIGHTSPEED · G522 · ASTRO A50 Gen 4 / Gen 5 / A50 X · ASTRO A20 X |
| 🎧 | **Razer** | Kraken V3 Pro · Kraken V4 / V4 Pro · BlackShark V2 Pro (PC и PlayStation) · BlackShark V3 / V3 X / V3 Pro · Barracuda X · Barracuda X Chroma · Nari |
| 🎧 | **HyperX** | Cloud Alpha Wireless · Cloud Alpha 2 · Cloud II Wireless · Cloud II Core · Cloud III / III S Wireless · Cloud Flight |
| 🎧 | **SteelSeries** | Семейство Arctis Nova · Arctis 1 / 7 / 9 / Pro Wireless · GameBuds |
| 🎧 | **Corsair** | Void / Void Pro / Void Elite · HS70 / HS70 Pro · HS80 MAX · Virtuoso |
| 🎧 | **Sony** | INZONE H5 · PULSE 3D |
| 🎧 | **Другие гарнитуры** | Audeze Maxwell / Maxwell 2 · JBL Quantum 800 · Turtle Beach Atlas Air · ROCCAT Syn Max Air · Fractal Design Scape · ASUS ROG Pelta · Jabra (Link 390) · MCHOSE V9 Pro / V9 Pro 2 / X9 · ATK Mercury M1 |
| 🎵 | **Наушники** | Apple AirPods и Beats · Motorola Moto Buds · любые Bluetooth-наушники, передающие заряд в Windows |
| 🖱️ | **Logitech** | HID++ мыши и клавиатуры на приёмниках Unifying, Bolt, LIGHTSPEED и Nano, по проводу или Bluetooth (например, G305, PRO X2 SUPERSTRIKE), без списка моделей · Logitech G HUB |
| 🖱️ | **Razer** | Беспроводные мыши, клавиатуры и приёмники HyperSpeed на протоколе Razer |
| 🖱️ | **SteelSeries** | Aerox 3 / 5 / 9 Wireless · Prime Wireless · Rival 650 |
| 🖱️ | **Corsair · HyperX** | Мыши Corsair Slipstream · HyperX Pulsefire |
| 🖱️ | **ASUS ROG / TUF** | Harpe Ace · Strix Impact II · другие беспроводные мыши ROG / TUF · приёмник ROG Omni |
| 🖱️ | **Киберспортивные мыши** | Endgame Gear OP1w / XM2w 4K · BenQ ZOWIE серии DW · Pulsar X2 V2 · LAMZU · WLMOUSE Beast X · G-Wolves HTS · Hitscan Hyperlight · Ninjutso Sora V2 · RAWM Leviathan V4 · NZXT Lift Elite · FNATIC BOLT |
| 🖱️ | **VXE / ATK** | Семейство VXE R1 · ATK A9 · ATK X1 · ATK N9 Pro / N9 Ultra |
| 🖱️ | **Другие мыши** | AJAZZ AJ139 / AJ159 / семейство AJ179 · Attack Shark X1 / X11 · AULA X9 / V9 · MCHOSE K7 / L7 / M7 / A7 / G3 · Darmoshark M3 / M3S / M3 PRO · Redragon M913 / M915 / M602-KS / M690 Pro · Rapoo · Incott · Machenike L7 · DAREU EM901X · Fantech Raigor III · Delux M800 Pro / M900 · EWEADN X23 Pro · IPI PIAO · Niceboy MW400 |
| ⌨️ | **Клавиатуры** | Keychron (Keychron Link) · Keychron Nape Pro · AULA F75 / F75 Max / F87 / F99 / F108 · AJAZZ AK820 MAX · EPOMAKER EA75 · MCHOSE · DAREU EK75 Pro · MageGee Light87 · Yunzii B87 · VGN / Evision · Cidoo QK61 V2 · SteelSeries Apex Pro TKL Wireless |
| 🎮 | **Геймпады** | Контроллеры Xbox · DualShock 4 · DualSense / DualSense Edge · 8BitDo Ultimate 2 · Flydigi Apex 6 / Vader 5 Pro · GameSir G7 Pro 8K · BETOP BTP-KP70A · Steam Controller |
| 🎙️ | **Микрофоны** | Hollyland LARK A2 |
| 🔵 | **Любые устройства** | Bluetooth-устройства со стандартной службой батареи (HFP / GATT) · HID-устройства со стандартным полем заряда |

### Освещение

✅ проверено на реальном железе · 🧪 сделано по открытым описаниям протоколов, ждёт подтверждения

| | Бренд | Устройства |
|:---:|---|---|
| ✅ | **Razer** | BlackWidow V4 Pro · Basilisk V3 Pro |
| 🧪 | **Razer** | ещё около 90 клавиатур, мышей, ковриков и док-станций с Chroma · старые устройства Chroma (BlackWidow Chroma, Mamba, Naga Chroma, Firefly...) · Kraken V3 / V3 X / V3 HyperSense · Kraken Kitty V2 Pro |
| ✅ | **Windows Dynamic Lighting** | Gigabyte B850M EAGLE WIFI7 вместе с корпусными вентиляторами |
| 🧪 | **Windows Dynamic Lighting** | любая другая плата, клавиатура, мышь или лента из списка *Параметры Windows → Персонализация → Динамическое освещение* |
| 🧪 | **ASUS ROG / TUF** | мыши Gladius, Chakram, Keris, Harpe, Strix Impact, Pugio, Spatha X, TUF M3 / M5 · клавиатуры Azoth, Falchion, Strix Scope, Strix Flare, TUF K1-K7 · коврики Balteus · подставки Throne |
| 🧪 | **SteelSeries** | мыши Aerox 3 / 5 / 9, Prime, Rival и Sensei · QcK Prism Cloth · клавиатуры Apex 3 / 5 / 7 / 9 / Pro |
| 🧪 | **Logitech G** | мыши G403, G502, G703, G900, G903, G PRO Wireless · клавиатуры G213, G410, G512, G513, G810, G910, G PRO · гарнитуры G633, G635, G733, G933, G935 · G560 · POWERPLAY |
| 🧪 | **NZXT** | HUE 2 · Smart Device V1 / V2 · RGB & Fan Controller · Kraken X2 / X3 / Z3 · платы N7 |
| 🧪 | **Lian Li** | Uni Hub SL / AL / SL-Infinity / SL V2 · Strimer L-Connect |
| 🧪 | **Cooler Master** | ARGB Controller · ARGB Gen 2 A1 / A1 Mini |
| 🧪 | **HyperX** | Pulsefire Dart |

Там, где у устройства есть временная память, GearBar пишет подсветку только в неё и никогда не обновляет прошивку.
Точный список моделей — в [DEVICE-COVERAGE.md](DEVICE-COVERAGE.md#lighting).

Не поддерживаются: подсветка Corsair, MSI и ASRock, материнские платы ASUS Aura, оперативная память и видеокарты.
Их протоколы требуют непрерывной передачи, пишут в постоянную память, нуждаются в драйвере ядра или не
подтверждены как безопасные.

> [!TIP]
> Часть моделей реализована по открытой документации протоколов и ещё ждёт проверки на реальном железе.
> Если ваше устройство работает (или нет) — откройте issue с *Отчётом об устройствах*: это очень помогает.

### Обновления

GearBar ищет новый [релиз](https://github.com/vdgmstd/Gearbar/releases) вскоре после запуска и затем каждые шесть часов.
Файл скачивается по HTTPS, сверяется с `SHA256.txt` этого релиза и ставится, когда окна GearBar закрыты, а на экране нет
полноэкранной игры, фильма или презентации; настройки сохраняются. Портативный `GearBar.exe` заменяет себя в своей папке.
И поиск, и установку можно отключить в *Параметры → Система*.

Версии до 1.4.7 включительно сами не обновляются: следующую нужно один раз поставить вручную.

## Решение проблем

| Проблема | Что попробовать |
|---|---|
| Устройство не отображается | Нажмите **Обновить устройства**. Проверьте, что приёмник подключён, а устройство включено. Затем попробуйте **Добавить устройство**. |
| Вместо заряда `–` | Некоторые устройства отвечают только когда активны: пошевелите мышь или нажмите клавишу. Некоторые приёмники отвечают через несколько секунд. |
| Виджет пропал | Возможно, панель задач заполнена: GearBar показывает значки в области уведомлений, пока не освободится место. Перенесите виджет на другую сторону трея в *Параметры → Панель задач*. |
| Bluetooth-наушники звучат плохо | Включите *Параметры → Bluetooth → Исправить качество звука Bluetooth*. |
| Подсветка сама меняется обратно | Её перекрашивает фирменная программа (Synapse, Armoury Crate, G HUB...). Отключите в ней подсветку или закройте её. |
| Фирменные программы | GearBar работает рядом с G HUB, Synapse, SteelSeries GG и другими, а G HUB и GG читает напрямую, когда они запущены. Рядом с Synapse некоторые гарнитуры Razer отвечают через несколько секунд. |

## Конфиденциальность

GearBar не собирает телеметрию и не требует аккаунта. Он подключается к GitHub, чтобы искать и скачивать обновления
(отключается в *Параметры → Система*), и к локальным службам производителей на `127.0.0.1` (Logitech G HUB,
SteelSeries GG), если они установлены. Сведения о вас и ваших устройствах не отправляются.

---

## Сборка из исходников

<details>
<summary><b>Требования, сборка, линтеры и выпуск релиза</b></summary>

<br>

**Требования**

- Rust **1.100+** (версия закреплена в [`rust-toolchain.toml`](rust-toolchain.toml), `rustup` поставит её сам)
- Windows 10/11 с MSVC Build Tools **или** Linux / WSL с [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin)
  и `llvm-rc` в `PATH`
- [Inno Setup 6](https://jrsoftware.org/isinfo.php) для установщика (необязательно)

**Сборка в Windows**

```powershell
git clone https://github.com/vdgmstd/Gearbar.git
cd Gearbar
cargo build --release            # target\release\GearBar.exe
cargo test --release
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" installer.iss   # target\release\GearBar-Setup.exe
```

**Кросс-компиляция из Linux / WSL**

```bash
cargo install cargo-xwin
export PATH=/usr/lib/llvm-21/bin:$PATH   # llvm-rc для иконки и манифеста
cargo xwin build --release --target x86_64-pc-windows-msvc
```

**Линтеры**

```bash
cargo fmt --all --check
cargo clippy --release --all-targets -- -D warnings
```

Уровни линтов — в секции `[lints]` файла [`Cargo.toml`](Cargo.toml), правила форматирования — в [`rustfmt.toml`](rustfmt.toml).

**Ветки и релизы**

Проект работает по git flow: `master` — выпущенный код, `develop` — следующая версия, работа ведётся в ветках
`feature/*`, `release/*` и `hotfix/*`. Коммиты оформляются по [Conventional Commits](https://www.conventionalcommits.org)
(`feat(drivers): add Razer Viper V3 Pro`, `fix(flyout): …`).

Чтобы выпустить релиз: поднимите версию в `Cargo.toml` и `VERSION`, добавьте раздел в [`CHANGELOG.md`](CHANGELOG.md),
влейте в `master` и запушьте тег `vX.Y.Z`. [Release workflow](.github/workflows/release.yml) прогонит тесты, соберёт
exe и установщик, сформирует `SHA256.txt` и опубликует релиз на GitHub с разделом changelog в описании.

</details>

## Лицензия

GearBar © 2026 [coldestheart](https://github.com/coldestheart), распространяется по лицензии
[GNU General Public License v3.0 или новее](LICENSE).

Код можно свободно использовать, изучать, изменять и распространять, в том числе в своих проектах, при условии что
производные работы остаются под GPL и сохраняют уведомление об авторских правах с указанием автора и этого репозитория.
Источники сведений о протоколах перечислены в [NOTICE](NOTICE).

Названия продуктов и товарные знаки принадлежат их владельцам и используются только для обозначения совместимых устройств.
