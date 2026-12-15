<p align="center">
  <img src="assets/icons/app/icon.svg" width="96" height="96" alt="">
</p>

<h1 align="center">Yapfast Plugins</h1>

<p align="center">
  <a href="https://github.com/Clarerta/yapfast-plugins/releases/latest"><img src="https://img.shields.io/github/v/release/Clarerta/yapfast-plugins?label=latest&color=f0b232" alt="Последний релиз"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0078D4" alt="Windows 10 и 11, x64">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/Clarerta/yapfast-plugins?color=blue" alt="Лицензия: GPL 3.0"></a>
</p>

<p align="center">
  <b>Yapfast с плагинами и автоматическими обновлениями.</b><br>
  MessageLogger, скрытые каналы, звуковая панель без Nitro, FakeDeafen.
</p>

<p align="center">
  <a href="https://github.com/Clarerta/yapfast-plugins/releases/latest"><b>Скачать для Windows</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/yapfast/yapfast"><b>Оригинальный Yapfast</b></a>
</p>

## Что это

Это **личная сборка** [Yapfast](https://github.com/yapfast/yapfast) на базе
upstream-версии **v0.5.1**. В неё добавлены плагины и собственный апдейтер.
Это не официальный релиз Yapfast, и он не связан с его авторами.

Главное отличие от обычной сборки: клиент сам проверяет этот репозиторий на
GitHub и сам обновляется при запуске. Один раз программу ставит человек,
дальше новые версии приходят сами.

## Установка

1. Скачай `yapfast.exe` из [последнего релиза](https://github.com/Clarerta/yapfast-plugins/releases/latest).
2. Положи файл в **записываемую папку**, например `C:\Yapfast\`.
   Не ставь в `C:\Program Files`: там Windows не даст апдейтеру заменить exe.
3. Запусти `yapfast.exe`. Если появится SmartScreen:
   **Подробнее → Выполнить в любом случае**.
4. Проверить версию можно в настройках (About) или командой:

   ```powershell
   .\yapfast.exe --version
   ```

Аккаунт, настройки и кэш хранятся отдельно от exe, поэтому перенос программы
в другую папку их не удаляет.

## Автообновление

При каждом запуске release-сборка в фоне:

1. Запрашивает `releases/latest` этого репозитория.
2. Сравнивает версию релиза со своей.
3. Если доступна новая — показывает в окне Yapfast сообщение о загрузке и
   скачивает `yapfast.exe` и `SHA256SUMS.txt` во временную папку.
4. Проверяет SHA-256 скачанного файла.
5. Показывает в окне сообщение о готовности и перезапуске, затем без
   подтверждения запускает helper: он ждёт выхода Yapfast, переименовывает
   старый файл в `yapfast.old.exe`, ставит новый и запускает его. Если новая
   версия сразу падает, helper возвращает старую и больше не пытается
   обновиться в этом запуске.
6. Через минуту после успешного старта `yapfast.old.exe` удаляется.

Подтверждение не спрашивается: обновление ставится само. Если сети нет или
GitHub недоступен, клиент просто продолжает работать на старой версии. Если
ошибка случилась при загрузке или установке, она показывается сообщением
внутри окна Yapfast.

В Windows нажми правой кнопкой на значок Yapfast в трее и выбери
**Check for updates**. Откроется окно с ходом проверки этого репозитория.
Если обновлений нет или проверка завершилась ошибкой, сообщение останется
до нажатия «Скрыть». Новая версия устанавливается так же, как при запуске.

### Новые версии оригинального YapFast

В Settings → About можно проверить базу вручную, прочитать список изменений
и пропустить конкретную версию. По умолчанию клиент проверяет стабильные
релизы при запуске и каждые 12 часов. Проверку можно отключить. При первой
автоматической проверке, обнаружившей новую версию, появится уведомление
с кнопкой «Подробнее». Оригинал поверх сборки с плагинами не устанавливается.
Команда Check for updates в трее Windows проверяет оба репозитория.

## Что добавлено

- Цвета кода `ansi` видны и после раскрытия спойлера.
- `@everyone` и `@here` выделены жёлтым фоном с контрастным текстом.
- Длинное название группы при трансляции обрезается в панели «Your screen».

- **MessageLogger** — кэш сообщений, пометки удалённых, история правок,
  игнор-листы и история сообщения по правому клику.
- **ShowHiddenChannels** — скрытые каналы видны в списке.
- **Звуковая панель без Nitro** — звуки с чужих серверов проигрываются через
  микрофон, если Discord не разрешает нативное воспроизведение.
- **FakeDeafen** — режим «наушники сняты» без потери звука.
- **Стрелка в звонке ЛС** — слева под звонком, как в Discord: стрелка вниз
  прячет чат и разворачивает звонок на всю высоту, стрелка вверх возвращает чат.
  Пока чат скрыт, новые сообщения не отмечаются прочитанными.
- **Панель голосовой связи** — блок «Your screen» стоит над «Voice connected».
- **Звуки Discord** — в Sounds выбирается дефолтный набор Discord или
  новогодний Winter Holiday; каждый звук соответствует тому же действию, что и
  в Discord.
- **Автообновление** — встроенный апдейтер из GitHub Releases.
- Разные правки интерфейса, подсказки полей бота и оптимизация оверлея звонка.

## Версии

Версия выглядит так:

```text
0.5.1-plugins.1
```

- `0.5.1` — версия upstream Yapfast, на которой основана сборка;
- `plugins.N` — номер плагинной сборки.

Суффикс нужен, чтобы теги не пересекались с официальными тегами Yapfast.
Текущая версия всегда видна на странице
[Releases](https://github.com/Clarerta/yapfast-plugins/releases).

## Сборка из исходников

Нужны Rust из `rust-toolchain.toml`, Git, а на Windows ещё Visual Studio Build
Tools с C++, Windows SDK, LLVM/Clang (`clang-cl`, `libclang`) и NASM. Подробнее
о требованиях — в [docs/building.md](docs/building.md#windows).

Из папки проекта в Developer PowerShell для VS:

```powershell
$env:CARGO_TARGET_DIR = 'C:\yft'
$env:YAPFAST_RELEASE = '1'
cargo build --locked --profile fast
```

Готовый файл:

```text
C:\yft\fast\yapfast.exe
```

`YAPFAST_RELEASE=1` важен: без него собирается development-версия, которая
**не проверяет обновления**.

Проверки перед публикацией:

```powershell
cargo fmt --all
cargo check --locked --workspace --profile fast
cargo test --locked --profile fast --bin yapfast
```

## Публикация новой версии

Нужен [GitHub CLI](https://cli.github.com) с выполненным `gh auth login`.
Рабочее дерево должно быть чистым: сначала закоммить изменения.

```powershell
git add -A
git commit -m "что изменил"
powershell -ExecutionPolicy Bypass -File .\publish.ps1
```

Скрипт сам:

1. Поднимает номер: `0.5.1-plugins.N` → `0.5.1-plugins.(N+1)`.
2. Собирает release-версию с `YAPFAST_RELEASE=1`.
3. Считает SHA-256 и создаёт `SHA256SUMS.txt`.
4. Коммитит версию, ставит тег и пушит в GitHub.
5. Создаёт Release с `yapfast.exe` и `SHA256SUMS.txt`.

После этого установленные копии при следующем запуске сами скачают новую
версию и перезапустятся в неё.

## Обновление базы Yapfast

Когда upstream выпускает новую версию, например `v0.6.0`:

```powershell
git fetch upstream --tags
git switch -c update/upstream-0.6.0
git merge --no-commit --no-ff v0.6.0
# Разрешить конфликты, проверить сборку, завершить слияние и принять ветку в main.
# После проверки и одобрения выпуска запустить из main
powershell -ExecutionPolicy Bypass -File .\publish.ps1 -Version 0.6.0-plugins.1
```

Дальше снова достаточно обычного `.\publish.ps1`.

## Структура проекта

| Путь | Что там |
| --- | --- |
| `src/plugins_update.rs` | Проверка GitHub, скачивание, фоновое обновление, helper |
| `src/main.rs` | Запуск приложения и подключение апдейтера |
| `crates/yapfast-core/src/soundboard.rs` | Звуковая панель |
| `crates/yapfast-core/src/discord_audio.rs` | Микрофон и подмешивание звуков |
| `crates/yapfast-core/src/discord_voice.rs` | Голосовые команды Discord |
| `crates/yapfast-core/src/discord_text/message_log.rs` | MessageLogger |
| `crates/yapfast-core/src/discord_text/channels.rs` | Скрытые каналы |
| `crates/yapfast-iced/src/` | Интерфейс на iced |
| `crates/yapfast-iced/src/call/dock.rs` | Панель голосовой связи слева внизу |
| `crates/yapfast-iced/src/call/dm.rs` | Звонок в ЛС и скрытие чата |
| `publish.ps1` | Сборка и публикация релиза |

## Лицензия

Yapfast распространяется по [GNU GPL v3 или новее](LICENSE).
Исходный проект: [yapfast/yapfast](https://github.com/yapfast/yapfast).
Оригинальный README сохранён в [README.upstream.md](README.upstream.md).

Yapfast не связан с Discord Inc. и не одобрен ею. Discord — торговая марка
Discord Inc.
