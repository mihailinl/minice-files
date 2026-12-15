//! What Files says, in the system's language (glass `i18n`: English, or Russian when the system is Russian).
//!
//! - `tr("Open")`: a fixed string; the English text is the key.
//! - `trf("Rename “{name}”", &[("name", n)])`: a template with named slots (Russian word order differs).
//! - `trn("{n} item|{n} items", n)`: a count; the Russian entry has three forms, `"{n} объект|{n} объекта|{n} объектов"`.
//! - `trk!("Folder")`: marks a key kept in a `const` table and translated where it is shown (`tr(kind.label)`).
//!
//! (`tr`, not `t`: `t` is the tokens in most views.)
//!
//! The tests below read `src/` and fail when a key has no Russian entry, an entry is unused, or an English-looking
//! literal sits outside these calls (the allow-list says why each exception is not UI).
use minice_glass::i18n::{self, Lang};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The language Files speaks. Test builds speak English unless a test scopes Russian (`i18n::scoped`), so their
/// assertions do not depend on the machine's locale.
pub fn lang() -> Lang {
    #[cfg(test)]
    {
        i18n::overridden().unwrap_or(Lang::En)
    }
    #[cfg(not(test))]
    {
        i18n::lang()
    }
}

pub fn is_ru() -> bool {
    lang() == Lang::Ru
}

/// The string `en` in the current language.
pub fn tr(en: &'static str) -> &'static str {
    lang().pick(en, ru)
}

/// A template in the current language with its `{name}` slots filled.
pub fn trf(en: &'static str, args: &[(&str, &str)]) -> String {
    i18n::fill(tr(en), args)
}

/// The plural form of `forms` for `n`, with `{n}` filled.
pub fn trn(forms: &'static str, n: u64) -> String {
    i18n::plural(lang(), n, tr(forms)).replace("{n}", &n.to_string())
}

/// `trk!("Folder")`: a key in a `const` table (the literal itself, so it stays a constant), translated where it is
/// shown with [`tr`].
macro_rules! trk {
    ($en:literal) => {
        $en
    };
}
pub(crate) use trk;

pub use minice_glass::i18n::fill;

/// An io error as the end of a sentence ("permission denied", "нет доступа"): the common cases in words, else the
/// system's text in lowercase without Rust's " (os error N)". The system's text is English, so Russian words more
/// cases (a read-only disk, a busy one, …).
pub fn io_error(e: &std::io::Error) -> String {
    let common = match (e.raw_os_error(), e.kind()) {
        (Some(libc::ENOSPC), _) => Some(tr("not enough free space")),
        (_, std::io::ErrorKind::PermissionDenied) => Some(tr("permission denied")),
        (_, std::io::ErrorKind::NotFound) => Some(tr("no longer exists")),
        (_, std::io::ErrorKind::AlreadyExists) => Some(tr("an item with that name already exists")),
        _ => None,
    };
    let russian_only = || match e.raw_os_error()? {
        libc::EROFS => Some(tr("the disk is read-only")),
        libc::ENOTEMPTY => Some(tr("the folder is not empty")),
        libc::EBUSY => Some(tr("it is in use")),
        libc::ENAMETOOLONG => Some(tr("the name is too long")),
        libc::EXDEV => Some(tr("it is on another disk")),
        libc::EIO => Some(tr("the disk could not be read")),
        _ => None,
    };
    match common.or_else(|| is_ru().then(russian_only).flatten()) {
        Some(w) => w.to_owned(),
        None => system_text(e).to_lowercase(),
    }
}

/// The system's text of an io error without Rust's " (os error N)".
pub fn system_text(e: &std::io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error").next().unwrap_or(&s).to_owned()
}

/// A formatted number with the language's decimal separator ("1.5" / "1,5").
pub fn decimal(formatted: String) -> String {
    i18n::decimal(lang(), formatted)
}

fn ru(en: &str) -> Option<&'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| RU.iter().copied().collect()).get(en).copied()
}

/// English key → Russian.
const RU: &[(&str, &str)] = &[
    ("7-Zip archive", "Архив 7-Zip"),
    ("Access", "Доступ"),
    ("A file with this name already exists in {place}. Replacing it overwrites its contents.", "Файл с таким именем уже есть в папке {place}. Замена перезапишет его содержимое."),
    ("All files", "Все файлы"),
    ("Android app", "Android-приложение"),
    ("an item with that name already exists", "объект с таким именем уже есть"),
    ("an item with that name already exists in the original place", "в исходной папке уже есть объект с таким именем"),
    ("a part it needs to start is missing", "не хватает компонента, нужного для запуска"),
    ("A passphrase is needed", "Нужен пароль"),
    ("App launcher", "Ярлык приложения"),
    ("Apply to all ({n} more)", "Для всех (ещё {n})"),
    ("Archive", "Архив"),
    ("at least {count}", "минимум {count}"),
    ("at least {size}", "минимум {size}"),
    ("Cancel", "Отмена"),
    ("Cancelled", "Отменено"),
    ("cancelled; the item it was replacing is in the Trash", "отменено; заменяемый объект — в корзине"),
    ("Can't open this folder: {error}", "Не удалось открыть папку: {error}"),
    ("can't put a folder inside itself", "нельзя поместить папку внутрь неё самой"),
    ("can't replace a folder with an item inside it", "нельзя заменить папку объектом из неё самой"),
    ("Capacity", "Ёмкость"),
    ("Close", "Закрыть"),
    ("Close other tabs", "Закрыть другие вкладки"),
    ("Close tab", "Закрыть вкладку"),
    ("Compress", "Сжать"),
    ("Compressing {n} item|Compressing {n} items", "Сжатие {n} объекта|Сжатие {n} объектов|Сжатие {n} объектов"),
    ("Compressing “{what}”", "Сжатие «{what}»"),
    ("Connection", "Подключение"),
    ("Contents", "Содержимое"),
    ("Copy", "Копировать"),
    ("Copying {n} item to “{dst}”|Copying {n} items to “{dst}”", "Копирование {n} объекта в «{dst}»|Копирование {n} объектов в «{dst}»|Копирование {n} объектов в «{dst}»"),
    ("Copying “{what}” to “{dst}”", "Копирование «{what}» в «{dst}»"),
    ("Copy mount path", "Копировать путь к диску"),
    ("Copy path", "Копировать путь"),
    ("could not compress", "не удалось сжать"),
    ("Could not eject: {error}", "Не удалось извлечь: {error}"),
    ("Could not launch “{name}”", "Не удалось запустить «{name}»"),
    ("Could not lock: {error}", "Не удалось заблокировать: {error}"),
    ("Could not make “{name}” executable: {error}", "Не удалось сделать «{name}» исполняемым: {error}"),
    ("Could not open {name}", "Не удалось открыть {name}"),
    ("Could not open the disk: {error}", "Не удалось открыть диск: {error}"),
    ("Could not run “{name}”: {missing} is not installed", "Не удалось запустить «{name}»: не установлен {missing}"),
    ("Could not run “{name}”: {why}", "Не удалось запустить «{name}»: {why}"),
    ("Could not start a terminal", "Не удалось запустить терминал"),
    ("Could not unmount: {error}", "Не удалось отключить: {error}"),
    ("Couldn't create the folder: {error}", "Не удалось создать папку: {error}"),
    ("couldn't move the old item to the Trash ({error})", "не удалось переместить старый объект в корзину ({error})"),
    ("Couldn't rename: {error}", "Не удалось переименовать: {error}"),
    ("Counting…", "Подсчёт…"),
    ("Created", "Создан"),
    ("C source", "Исходный код C"),
    ("C++ source", "Исходный код C++"),
    ("CSV table", "Таблица CSV"),
    ("Cut", "Вырезать"),
    ("Debian package", "Пакет Debian"),
    ("Delete", "Удалить"),
    ("Delete “{first}”?", "Удалить «{first}»?"),
    ("Delete {n} item?|Delete {n} items?", "Удалить {n} объект?|Удалить {n} объекта?|Удалить {n} объектов?"),
    ("Delete permanently", "Удалить навсегда"),
    ("Deleting {n} item|Deleting {n} items", "Удаление {n} объекта|Удаление {n} объектов|Удаление {n} объектов"),
    ("Deleting “{what}”", "Удаление «{what}»"),
    ("Desktop", "Рабочий стол"),
    ("Device", "Устройство"),
    ("Devices", "Устройства"),
    ("Dimensions", "Размеры"),
    ("Disk", "Диск"),
    ("Disk image", "Образ диска"),
    ("Document", "Документ"),
    ("Documents", "Документы"),
    ("{done} of {total}", "{done} из {total}"),
    ("{done} of {total} items", "Объекты: {done} из {total}"),
    ("Downloads", "Загрузки"),
    ("Duplicating {n} item|Duplicating {n} items", "Дублирование {n} объекта|Дублирование {n} объектов|Дублирование {n} объектов"),
    ("Duplicating “{what}”", "Дублирование «{what}»"),
    ("{e} archive", "{e}-архив"),
    ("{e} audio", "{e}-аудио"),
    ("{e} config", "Настройки {e}"),
    ("{e} document", "{e}-документ"),
    ("{e} file", "Файл {e}"),
    ("{e} image", "{e}-изображение"),
    ("Eject", "Извлечь"),
    ("{e} model", "Модель {e}"),
    ("Empty folder", "Пустая папка"),
    ("Empty the Trash? {n} item is in it.|Empty the Trash? {n} items are in it.", "Очистить корзину? В ней {n} объект.|Очистить корзину? В ней {n} объекта.|Очистить корзину? В ней {n} объектов."),
    ("Empty Trash", "Очистить корзину"),
    ("Encrypted ({v}), locked", "Зашифрован ({v}), заблокирован"),
    ("Encrypted ({v}), unlocked", "Зашифрован ({v}), разблокирован"),
    ("Encryption", "Шифрование"),
    ("{e} source", "Исходный код {e}"),
    ("{e} text", "Текст {e}"),
    ("{e} video", "{e}-видео"),
    ("Executable", "Программа"),
    ("Filesystem", "Файловая система"),
    ("Folder", "Папка"),
    ("Font", "Шрифт"),
    ("Free", "Свободно"),
    ("Git", "Git"),
    ("Gzip archive", "Gzip-архив"),
    ("Hide hidden files", "Не показывать скрытые файлы"),
    ("Home", "Домашняя папка"),
    ("HTML page", "Веб-страница"),
    ("{interp} is not installed", "не установлен {interp}"),
    ("It is an executable script. Run it as a program, or open it to read it.", "Это исполняемый скрипт. Запустите его как программу или откройте, чтобы прочитать."),
    ("it is in use", "занято другой программой"),
    ("it is not a program for this computer", "это программа не для этого компьютера"),
    ("it is on another disk", "объект на другом диске"),
    ("it is on another volume (a mount point), so it was not deleted", "он на другом томе (точка монтирования), поэтому не удалён"),
    ("It will be gone for good: this cannot be undone.", "Объект будет удалён навсегда, это нельзя отменить."),
    ("JavaScript", "JavaScript"),
    ("Keep both", "Оставить оба"),
    ("Kind", "Тип"),
    ("Label", "Метка"),
    ("Launch “{name}”?", "Запустить «{name}»?"),
    ("Link to", "Ссылка на"),
    ("Location", "Расположение"),
    ("Lock", "Заблокировать"),
    ("Locked", "Заблокирован"),
    ("Log file", "Журнал"),
    ("Make executable and run", "Сделать исполняемым и запустить"),
    ("Markdown", "Markdown"),
    ("Model", "Модель"),
    ("Modified", "Изменён"),
    ("Mount point", "Точка монтирования"),
    ("moved; {n} item that changed during the move was left in the original place|moved; {n} items that changed during the move were left in the original place", "перемещено; {n} объект, изменившийся при перемещении, остался на месте|перемещено; {n} объекта, изменившихся при перемещении, остались на месте|перемещено; {n} объектов, изменившихся при перемещении, остались на месте"),
    ("Move to Trash", "Удалить в корзину"),
    ("Moving {n} item to “{dst}”|Moving {n} items to “{dst}”", "Перемещение {n} объекта в «{dst}»|Перемещение {n} объектов в «{dst}»|Перемещение {n} объектов в «{dst}»"),
    ("Moving {n} item to the Trash|Moving {n} items to the Trash", "Перемещение {n} объекта в корзину|Перемещение {n} объектов в корзину|Перемещение {n} объектов в корзину"),
    ("Moving “{what}” to “{dst}”", "Перемещение «{what}» в «{dst}»"),
    ("Moving “{what}” to the Trash", "Перемещение «{what}» в корзину"),
    ("Music", "Музыка"),
    ("Name", "Имя"),
    ("“{name}” already exists in {place}", "«{name}» уже есть в папке {place}"),
    ("“{name}” can be removed", "«{name}» можно извлечь"),
    ("“{name}” can run only once it is. Do that only if you trust where it came from.", "«{name}» запустится только после этого. Делайте так, только если доверяете источнику."),
    ("“{name}” locked", "«{name}» заблокирован"),
    ("names can't contain “/”", "имя не может содержать «/»"),
    ("{name} selected", "Выбрано: {name}"),
    ("“{name}” unmounted", "«{name}» отключён"),
    ("{n} byte|{n} bytes", "{n} байт|{n} байта|{n} байт"),
    ("{n} changed", "изменено: {n}"),
    ("Network", "Сеть"),
    ("Network disk", "Сетевой диск"),
    ("New folder", "Новая папка"),
    ("New tab", "Новая вкладка"),
    ("{n} file|{n} files", "{n} файл|{n} файла|{n} файлов"),
    ("{n} file to|{n} files to", "{n} файл в|{n} файла в|{n} файлов в"),
    ("{n} folder|{n} folders", "{n} папка|{n} папки|{n} папок"),
    ("{n} h left", "осталось {n} ч"),
    ("{n} item failed. “{name}”: {error}|{n} items failed. “{name}”: {error}", "Ошибок: {n}. «{name}»: {error}|Ошибок: {n}. «{name}»: {error}|Ошибок: {n}. «{name}»: {error}"),
    ("{n} item|{n} items", "{n} объект|{n} объекта|{n} объектов"),
    ("{n} min left", "осталось {n} мин"),
    ("No access", "Нет доступа"),
    ("No app is set to open this kind of file", "Нет приложения для файлов этого типа"),
    ("No desktop portal to choose an app", "Нет портала рабочего стола для выбора приложения"),
    ("no file name", "нет имени файла"),
    ("no longer exists", "больше не существует"),
    ("No matches", "Ничего не найдено"),
    ("Not a folder", "Не папка"),
    ("Not a local path", "Не локальный путь"),
    ("Not an encrypted disk", "Диск не зашифрован"),
    ("not enough free space", "недостаточно места"),
    ("No terminal app found", "Терминал не найден"),
    ("Not found", "Не найдено"),
    ("Nothing matches", "Ничего не найдено"),
    ("Nothing selected", "Ничего не выбрано"),
    ("Not mounted", "Не подключён"),
    ("Not mounted (locked)", "Не подключён (заблокирован)"),
    ("no zip or tar on this system", "в системе нет zip или tar"),
    ("{n} photo to|{n} photos to", "{n} фото в|{n} фото в|{n} фото в"),
    ("{n} selected", "Выбрано: {n}"),
    ("{n} s left", "осталось {n} с"),
    ("NUL in name", "в имени есть символ NUL"),
    ("NUL in path", "в пути есть символ NUL"),
    ("Open", "Открыть"),
    ("Open as text", "Открыть как текст"),
    ("Opened", "Открыт"),
    ("Open File", "Открыть файл"),
    ("Open Files", "Открыть файлы"),
    ("Open in new tab", "Открыть в новой вкладке"),
    ("Open terminal here", "Открыть терминал здесь"),
    ("Open with", "Открыть в…"),
    ("Open with…", "Открыть с помощью…"),
    ("Passphrase", "Пароль"),
    ("Paste", "Вставить"),
    ("Paused", "Пауза"),
    ("PDF document", "PDF-документ"),
    ("permission denied", "нет доступа"),
    ("Permissions", "Права"),
    ("Pictures", "Изображения"),
    ("{place} — Files", "{place} — Файлы"),
    ("Places", "Места"),
    ("Plain text", "Обычный текст"),
    ("Preparing…", "Подготовка…"),
    ("Projects", "Проекты"),
    ("Properties", "Свойства"),
    ("Python script", "Скрипт Python"),
    ("Read and write", "Чтение и запись"),
    ("Read only", "Только чтение"),
    ("Recent", "Недавние"),
    ("Removable disk", "Съёмный диск"),
    ("Rename", "Переименовать"),
    ("Replace", "Заменить"),
    ("Replace “{name}”?", "Заменить «{name}»?"),
    ("Replacing it moves the existing folder and everything in it to the Trash.", "Замена переместит существующую папку со всем содержимым в корзину."),
    ("Replacing it moves the existing item to the Trash.", "Замена переместит существующий объект в корзину."),
    ("Run", "Запустить"),
    ("Run “{name}”?", "Запустить «{name}»?"),
    ("Rust source", "Исходный код Rust"),
    ("Save", "Сохранить"),
    ("Save File", "Сохранить файл"),
    ("Save Files", "Сохранить файлы"),
    ("Save here", "Сохранить сюда"),
    ("Save {n} File|Save {n} Files", "Сохранить {n} файл|Сохранить {n} файла|Сохранить {n} файлов"),
    ("SD card", "SD-карта"),
    ("Search {place}", "Поиск: {place}"),
    ("Select", "Выбрать"),
    ("Select a folder", "Выберите папку"),
    ("Select Folder", "Выбрать папку"),
    ("Selection", "Выделение"),
    ("Shell script", "Скрипт оболочки"),
    ("Show hidden files", "Показывать скрытые файлы"),
    ("Size", "Размер"),
    ("{size} ({bytes} bytes)", "{size} ({bytes} байт)"),
    ("{size} Encrypted Drive", "Зашифрованный диск {size}"),
    ("{size} free", "Свободно {size}"),
    ("{size} Volume", "Том {size}"),
    ("Skip", "Пропустить"),
    ("Sort by date", "Сортировать по дате"),
    ("Sort by kind", "Сортировать по типу"),
    ("Sort by name", "Сортировать по имени"),
    ("Sort by size", "Сортировать по размеру"),
    ("special files (devices, sockets, pipes) are not copied", "особые файлы (устройства, сокеты, каналы) не копируются"),
    ("{stem} copy{ext}", "{stem} копия{ext}"),
    ("{stem} copy {i}{ext}", "{stem} копия {i}{ext}"),
    ("Stop", "Отмена"),
    ("Stylesheet", "Таблица стилей"),
    ("System", "Система"),
    ("System disks are not unmounted here", "Системные диски здесь не отключаются"),
    ("Terminal", "Терминал"),
    ("that name is reserved", "это имя зарезервировано"),
    ("the copy could not be verified, the original was kept", "копию не удалось проверить, оригинал сохранён"),
    ("the disk could not be read", "не удалось прочитать диск"),
    ("The disk is not ready yet", "Диск ещё не готов"),
    ("the disk is read-only", "диск доступен только для чтения"),
    ("The disk service is not available", "Служба дисков недоступна"),
    ("the folder changed while it was being deleted", "папка изменилась во время удаления"),
    ("the folder is not empty", "папка не пуста"),
    ("; the item it was replacing is in the Trash", "; заменяемый объект — в корзине"),
    ("the name can't be empty", "имя не может быть пустым"),
    ("the name is too long", "слишком длинное имя"),
    ("the name is too long for the Trash (use Delete Permanently)", "имя слишком длинное для корзины (используйте «Удалить навсегда»)"),
    ("the volume's trash is not ours", "корзина на этом томе принадлежит другому пользователю"),
    ("They will be gone for good: this cannot be undone.", "Объекты будут удалены навсегда, это нельзя отменить."),
    ("This disk cannot be ejected", "Этот диск нельзя извлечь"),
    ("This disk is encrypted. Enter its passphrase to open it.", "Диск зашифрован. Введите пароль, чтобы открыть его."),
    ("This folder is empty", "Папка пуста"),
    ("This launcher isn’t marked as trusted. It runs:\n{exec}", "Ярлык не помечен как доверенный. Он запускает:\n{exec}"),
    ("This launcher isn’t marked as trusted. Launch it only if you trust where it came from.", "Ярлык не помечен как доверенный. Запускайте его, только если доверяете источнику."),
    ("This program isn’t marked as executable", "Программа не помечена как исполняемая"),
    ("this volume has no trash", "на этом томе нет корзины"),
    ("Today, {time}", "Сегодня, {time}"),
    ("Trash", "Корзина"),
    ("Trash is empty", "Корзина пуста"),
    ("Trust and launch", "Доверять и запустить"),
    ("Type", "Тип"),
    ("Type a path", "Введите путь"),
    ("TypeScript", "TypeScript"),
    ("Undo Copy", "Отмена копирования"),
    ("Undo Move", "Отмена перемещения"),
    ("Undo Move to Trash", "Отмена удаления в корзину"),
    ("Undo Rename", "Отмена переименования"),
    ("Unlock", "Разблокировать"),
    ("Unlock…", "Разблокировать…"),
    ("Unlocking…", "Разблокировка…"),
    ("Unlock “{name}”", "Разблокировать «{name}»"),
    ("Unmount", "Отключить"),
    ("untitled folder", "Новая папка"),
    ("Used", "Использовано"),
    ("{used} used · {free} free · {total} total", "Занято {used} · свободно {free} · всего {total}"),
    ("Videos", "Видео"),
    ("View as grid", "Показать значками"),
    ("View as list", "Показать списком"),
    ("Virtual", "Виртуальный"),
    ("Wrong passphrase", "Неверный пароль"),
    ("Wrong passphrase. Try again.", "Неверный пароль. Попробуйте ещё раз."),
    ("Yesterday, {time}", "Вчера, {time}"),
    ("Zstandard archive", "Zstandard-архив"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use minice_glass::i18n::audit;
    use std::collections::HashSet;

    const FNS: &[&str] = &["tr", "trf", "trn", "trk!"];

    /// (file, literal) pairs that read as English but are not shown to people, or read the same in every language.
    const ALLOWED: &[(&str, &str)] = &[
        // folder names on disk (the shown names go through tr): the XDG defaults, ~/Projects, the trash
        ("src/places.rs", "Desktop"),
        ("src/places.rs", "Documents"),
        ("src/places.rs", "Downloads"),
        ("src/places.rs", "Pictures"),
        ("src/places.rs", "Music"),
        ("src/places.rs", "Videos"),
        ("src/places.rs", "Projects"),
        ("src/ops/trash.rs", "Trash"),
        // keys of files Files reads: .desktop, .thumbnailer, gtk settings.ini, kdeglobals, PNG text chunks
        ("src/opener.rs", "[Desktop Entry]"),
        ("src/opener.rs", "Exec"),
        ("src/thumbnailers.rs", "[Thumbnailer Entry]"),
        ("src/thumbnailers.rs", "Exec"),
        ("src/thumbnailers.rs", "TryExec"),
        ("src/thumbnailers.rs", "MimeType"),
        ("src/recent.rs", "Settings"),
        ("src/recent.rs", "RecentDocuments"),
        ("src/recent.rs", "UseRecent"),
        ("src/thumbs.rs", "Software"),
        // D-Bus: systemd's transient unit (its Description is for `systemctl`), the OpenURI portal
        ("src/opener.rs", "CollectMode"),
        ("src/opener.rs", "Description"),
        ("src/opener.rs", "{name} (started from Files)"),
        ("src/opener.rs", "StartTransientUnit"),
        ("src/opener.rs", "OpenFile"),
        // the UDisks connection value "Network" compared, not shown; a bus name
        ("src/properties.rs", "Network"),
        ("src/udisks/mod.rs", "FireWire"),
        // Debug names
        ("src/dnd.rs", "DropReply"),
        ("src/dnd.rs", "Dnd"),
        // the chooser's failures go back to the asking app over D-Bus and to the log, not on screen
        ("src/portal/chooser.rs", "cannot start the dialog: {e}"),
        ("src/portal/chooser.rs", "the dialog gave no answer ({status:?})"),
        ("src/portal/mod.rs", "bad request: {e}"),
        ("src/portal/mod.rs", "the dialog window failed: {e}"),
        // recently-used.xbel errors: logged, the file is left alone
        ("src/recent.rs", "recently-used.xbel is not UTF-8"),
        ("src/recent.rs", "recently-used.xbel does not look like XBEL"),
        ("src/recent.rs", "no folder"),
        // a trace line (MINICE_FILES_TRACE) built before its eprintln
        ("src/ui/file_view.rs", "minice-files trace: folder gen {} first paint {:.1} ms after navigation ({} shown, listing {})"),
        // key names in menus, as KDE shows them in Russian too
        ("src/view/overlays.rs", "Enter"),
        ("src/view/overlays.rs", "Del"),
    ];

    /// Files whose literals are not UI: the script harness, the fake UDisks2 for tests, UDisks2's D-Bus names, this
    /// table.
    const SKIPPED_FILES: &[&str] = &["src/script.rs", "src/udisks/fake.rs", "src/udisks/bus.rs", "src/lang.rs", "src/testbus.rs"];

    fn sources() -> Vec<(String, String)> {
        audit::rust_sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
    }

    fn used_keys() -> Vec<audit::Literal> {
        sources().iter().flat_map(|(f, s)| audit::keys(&audit::literals(f, s), FNS)).collect()
    }

    #[test]
    fn every_key_has_a_russian_entry() {
        let missing: Vec<String> =
            used_keys().into_iter().filter(|k| ru(&k.text).is_none()).map(|k| format!("{}:{} {:?}", k.file, k.line, k.text)).collect();
        assert!(missing.is_empty(), "keys without a Russian entry:\n{}", missing.join("\n"));
    }

    #[test]
    fn every_entry_is_used_and_once() {
        let used: HashSet<String> = used_keys().into_iter().map(|k| k.text).collect();
        let mut seen = HashSet::new();
        for (en, _) in RU {
            assert!(seen.insert(*en), "{en:?} twice in the table");
            assert!(used.contains(*en), "{en:?} is in the table but no code uses it");
        }
    }

    #[test]
    fn entries_keep_their_slots_and_plural_forms() {
        let slots = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|(n, _)| n.to_owned()).collect();
            v.sort();
            v.dedup();
            v
        };
        for (en, ru) in RU {
            assert!(!ru.trim().is_empty(), "{en:?}: empty");
            assert_eq!(slots(en), slots(ru), "{en:?} → {ru:?}: the slots differ");
            if en.contains('|') {
                assert_eq!(en.split('|').count(), 2, "{en:?}: English plurals have one|other");
                assert_eq!(ru.split('|').count(), 3, "{ru:?}: Russian plurals have one|few|many");
            } else {
                assert!(!ru.contains('|'), "{ru:?}: a plural for a plain key");
            }
        }
    }

    #[test]
    fn no_english_literal_is_left_outside_the_table() {
        let allowed: HashSet<(&str, &str)> = ALLOWED.iter().copied().collect();
        let mut used_allowed: HashSet<(String, String)> = HashSet::new();
        let mut left = Vec::new();
        for (f, s) in sources() {
            if SKIPPED_FILES.contains(&f.as_str()) {
                continue;
            }
            for l in audit::literals(&f, &s) {
                if l.call.as_deref().is_some_and(|c| FNS.contains(&c)) {
                    continue;
                }
                if allowed.contains(&(f.as_str(), l.text.as_str())) {
                    used_allowed.insert((f.clone(), l.text.clone()));
                    continue;
                }
                if audit::looks_english(&l.text) {
                    left.push(format!("{}:{} {:?}", l.file, l.line, l.text));
                }
            }
        }
        assert!(left.is_empty(), "{} English literals outside tr()/trf()/trn()/trk!():\n{}", left.len(), left.join("\n"));
        let unused: Vec<_> = ALLOWED.iter().filter(|(f, l)| !used_allowed.contains(&(f.to_string(), l.to_string()))).collect();
        assert!(unused.is_empty(), "allow-list entries no literal needs: {unused:?}");
    }

    #[test]
    fn io_errors_in_words() {
        let denied = std::io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(io_error(&denied), "permission denied");
        assert_eq!(i18n::scoped(Lang::Ru, || io_error(&denied)), "нет доступа");
        assert_eq!(io_error(&std::io::Error::from_raw_os_error(libc::ENOSPC)), "not enough free space");
        let other = std::io::Error::other("Strange Thing");
        assert_eq!(io_error(&other), "strange thing");
        let rofs = std::io::Error::from_raw_os_error(libc::EROFS);
        assert_eq!(io_error(&rofs), "read-only file system", "English keeps the system's words");
        assert_eq!(i18n::scoped(Lang::Ru, || io_error(&rofs)), "диск доступен только для чтения");
    }

    #[test]
    fn russian_is_spoken_when_scoped() {
        if let Some((en, ru_text)) = RU.iter().find(|(en, _)| !en.contains(['|', '{'])) {
            assert_eq!(i18n::scoped(Lang::Ru, || tr(en)), *ru_text);
            assert_eq!(tr(en), *en, "tests speak English by default");
        }
    }
}
