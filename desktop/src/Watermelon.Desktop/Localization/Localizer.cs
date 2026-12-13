using System.ComponentModel;
using System.Globalization;

namespace Watermelon.Desktop.Localization;

/// <summary>
/// Minimal typed localization.
///
/// Strings live in code so the application has no satellite assemblies and no
/// runtime resource lookup. The indexer raises a property change for the whole
/// item array, so every binding that uses <c>{loc:Loc key}</c> refreshes when
/// the language changes.
/// </summary>
public sealed class Localizer : INotifyPropertyChanged
{
    public static Localizer Instance { get; } = new();

    public event PropertyChangedEventHandler? PropertyChanged;

    private static readonly Dictionary<string, (string English, string Russian)> Strings = new()
    {
        ["app.name"] = ("Watermelon", "Watermelon"),
        ["nav.add"] = ("Add", "Добавить"),
        ["nav.queue"] = ("Queue", "Очередь"),
        ["nav.library"] = ("Library", "Библиотека"),
        ["nav.settings"] = ("Settings", "Настройки"),
        ["nav.diagnostics"] = ("Diagnostics", "Диагностика"),
        ["add.title"] = ("Add download", "Новая загрузка"),
        ["add.subtitle"] = ("Paste a link, inspect it, choose what to download.", "Вставьте ссылку, проверьте её и выберите, что скачать."),
        ["add.url"] = ("Source URL", "Ссылка на источник"),
        ["add.url_mode"] = ("Link", "Ссылка"),
        ["add.search_mode"] = ("Search", "Поиск"),
        ["add.search_placeholder"] = ("Search query", "Поисковый запрос"),
        ["add.search_limit"] = ("Results", "Результатов"),
        ["add.inspect"] = ("Inspect", "Проверить"),
        ["add.inspecting"] = ("Inspecting...", "Проверка..."),
        ["add.download"] = ("Download", "Скачать"),
        ["add.quality"] = ("Quality", "Качество"),
        ["add.quality_hint"] = ("Heights are detected during inspection. Playlists and searches download the best available quality per item.", "Разрешения определяются при проверке. Для плейлистов и поиска скачивается лучшее доступное качество каждого элемента."),
        ["add.audio"] = ("Audio only", "Только аудио"),
        ["add.items"] = ("Items", "Элементы"),
        ["add.select_all"] = ("Select all", "Выбрать все"),
        ["add.select_none"] = ("Select none", "Снять выбор"),
        ["add.created"] = ("Queued", "Добавлено в очередь"),
        ["add.nothing"] = ("Nothing found yet.", "Пока ничего не найдено."),
        ["queue.title"] = ("Queue", "Очередь"),
        ["queue.empty"] = ("No downloads yet.", "Загрузок пока нет."),
        ["queue.pause"] = ("Pause", "Пауза"),
        ["queue.resume"] = ("Resume", "Продолжить"),
        ["queue.cancel"] = ("Cancel", "Отменить"),
        ["queue.remove"] = ("Remove", "Убрать"),
        ["queue.retry"] = ("Retry failed", "Повторить ошибки"),
        ["queue.tasks"] = ("Tasks", "Задачи"),
        ["queue.speed"] = ("Speed", "Скорость"),
        ["queue.eta"] = ("Remaining", "Осталось"),
        ["library.title"] = ("Library", "Библиотека"),
        ["library.search"] = ("Search", "Поиск"),
        ["library.empty"] = ("The library is empty.", "Библиотека пуста."),
        ["library.open"] = ("Open", "Открыть"),
        ["library.reveal"] = ("Show in folder", "Показать в папке"),
        ["library.delete"] = ("Remove", "Удалить"),
        ["settings.title"] = ("Settings", "Настройки"),
        ["settings.general"] = ("General", "Общие"),
        ["settings.downloads"] = ("Downloads", "Загрузки"),
        ["settings.appearance"] = ("Appearance", "Внешний вид"),
        ["settings.theme"] = ("Theme", "Тема"),
        ["settings.language"] = ("Language", "Язык"),
        ["settings.theme.system"] = ("System", "Системная"),
        ["settings.theme.light"] = ("Light", "Светлая"),
        ["settings.theme.dark"] = ("Dark", "Тёмная"),
        ["settings.language.system"] = ("System", "Системный"),
        ["settings.language.english"] = ("English", "Английский"),
        ["settings.language.russian"] = ("Russian", "Русский"),
        ["settings.concurrent"] = ("Concurrent downloads", "Одновременных загрузок"),
        ["settings.per_host"] = ("Concurrent per site", "Одновременно с одного сайта"),
        ["settings.window"] = ("Materialization window", "Окно материализации"),
        ["settings.probe_limit"] = ("Probe item limit", "Лимит элементов при проверке"),
        ["settings.save"] = ("Save", "Сохранить"),
        ["settings.saved"] = ("Saved", "Сохранено"),
        ["settings.output_roots"] = ("Output folders", "Папки вывода"),
        ["settings.add_folder"] = ("Add folder", "Добавить папку"),
        ["settings.notifications"] = ("Notifications", "Уведомления"),
        ["settings.tray"] = ("Minimize to tray", "Сворачивать в трей"),
        ["settings.autostart"] = ("Start with Windows", "Запускать с Windows"),
        ["settings.updates"] = ("Check for updates on start", "Проверять обновления при запуске"),
        ["diagnostics.title"] = ("Diagnostics", "Диагностика"),
        ["diagnostics.copy"] = ("Copy diagnostics", "Скопировать диагностику"),
        ["diagnostics.logs"] = ("Log", "Журнал"),
        ["status.connected"] = ("Connected", "Подключено"),
        ["status.connecting"] = ("Connecting...", "Подключение..."),
        ["status.disconnected"] = ("Disconnected", "Нет связи"),
        ["status.toolchain_missing"] = ("Download tools are not installed; open Settings to install them", "Инструменты загрузки не установлены; откройте настройки, чтобы установить их"),
        ["queue.state.draft"] = ("Draft", "Черновик"),
        ["queue.state.probing"] = ("Inspecting", "Проверка"),
        ["queue.state.ready"] = ("Ready", "Готово"),
        ["queue.state.queued"] = ("Queued", "В очереди"),
        ["queue.state.running"] = ("Downloading", "Загрузка"),
        ["queue.state.completed"] = ("Completed", "Завершено"),
        ["queue.state.completed_with_errors"] = ("Completed with errors", "Завершено с ошибками"),
        ["queue.state.failed"] = ("Failed", "Ошибка"),
        ["queue.state.canceled"] = ("Canceled", "Отменено"),
        ["queue.state.paused"] = ("Paused", "Пауза"),
        ["queue.state.interrupted"] = ("Interrupted", "Прервано"),
        ["queue.state.pending"] = ("Pending", "Ожидает"),
        ["queue.state.finalizing"] = ("Finalizing", "Финализация"),
        ["queue.state.canceling"] = ("Canceling", "Отмена"),
        ["queue.state.skipped"] = ("Skipped", "Пропущено"),
        ["common.ok"] = ("OK", "ОК"),
        ["common.cancel"] = ("Cancel", "Отмена"),
        ["common.close"] = ("Close", "Закрыть"),
        ["common.error"] = ("Error", "Ошибка"),
        ["common.unknown"] = ("Unknown", "Неизвестно"),
        ["common.refresh"] = ("Refresh", "Обновить"),
        ["common.delete_files"] = ("Delete files too", "Удалить и файлы"),
        ["error.code"] = ("Error code", "Код ошибки"),
        ["settings.network"] = ("Network", "Сеть"),
        ["settings.proxy_mode"] = ("Proxy mode", "Режим прокси"),
        ["settings.proxy_scheme"] = ("Scheme", "Схема"),
        ["settings.proxy_username"] = ("Username", "Пользователь"),
        ["settings.proxy_password"] = ("Password", "Пароль"),
        ["settings.proxy_clear"] = ("Clear the stored password", "Удалить сохранённый пароль"),
        ["settings.proxy_bypass"] = ("Bypass hosts, comma separated", "Исключения, через запятую"),
        ["settings.proxy_test"] = ("Test proxy", "Проверить прокси"),
        ["settings.proxy_ok"] = ("Connected in {0} ms", "Подключение за {0} мс"),
        ["settings.proxy_failed"] = ("Proxy test failed", "Проверка прокси не удалась"),
        ["settings.impersonate"] = ("Browser impersonation (optional)", "Имитация браузера (необязательно)"),
        ["settings.cookies"] = ("Cookies", "Куки"),
        ["settings.cookies_mode"] = ("Cookie mode", "Режим куки"),
        ["settings.cookies_collect"] = ("Collect from browser", "Собрать из браузера"),
        ["settings.cookies_import"] = ("Import file", "Импорт файла"),
        ["settings.cookies_path"] = ("Netscape cookie file", "Файл куки Netscape"),
        ["settings.cookies_browser"] = ("Browser", "Браузер"),
        ["settings.cookies_profile"] = ("Profile (optional)", "Профиль (необязательно)"),
        ["settings.cookies_use"] = ("Use", "Использовать"),
        ["settings.cookies_delete"] = ("Delete", "Удалить"),
        ["settings.cookies_empty"] = ("No cookie jars yet.", "Куки ещё не собраны."),
        ["settings.cookies_active"] = ("Active", "Активен"),
        ["settings.toolchain"] = ("Download tools", "Инструменты загрузки"),
        ["settings.toolchain_none"] = ("Not installed. The installer downloads them, or install them here.", "Не установлены. Установщик скачивает их, либо установите здесь."),
        ["settings.toolchain_health"] = ("Health", "Состояние"),
        ["settings.toolchain_capabilities"] = ("Capabilities", "Возможности"),
        ["settings.toolchain_update"] = ("Update tools", "Обновить инструменты"),
        ["settings.toolchain_check"] = ("Check tools on start", "Проверять инструменты при запуске"),
        ["settings.toolchain_updating"] = ("Downloading tools...", "Загрузка инструментов..."),
        ["settings.toolchain_ready"] = ("Tools updated", "Инструменты обновлены"),
        ["settings.manifests.application"] = ("Application", "Приложение"),
        ["settings.up_to_date"] = ("Up to date", "Актуальная версия"),
        ["diagnostics.core"] = ("Core", "Ядро"),
        ["diagnostics.os"] = ("System", "Система"),
        ["diagnostics.data"] = ("Data folder", "Папка данных"),
        ["diagnostics.database"] = ("Database", "База данных"),
        ["diagnostics.free"] = ("Free disk", "Свободно на диске"),
        ["diagnostics.toolchain"] = ("Toolchain", "Тулчейн"),
        ["diagnostics.toolchain_healthy"] = ("Healthy", "Исправен"),
        ["diagnostics.toolchain_missing"] = ("Not installed", "Не установлен"),
        ["add.already_in_library"] = ("already in library", "уже в библиотеке"),
        ["tray.open"] = ("Open", "Открыть"),
        ["tray.quit"] = ("Quit", "Выход"),
    };

    private string _language = "ru";

    private Localizer()
    {
        var system = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName;
        _language = system == "ru" ? "ru" : "en";
    }

    public string Language => _language;

    public void SetLanguage(string language)
    {
        if (language != "ru" && language != "en")
        {
            return;
        }
        if (_language == language)
        {
            return;
        }
        _language = language;
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs("Item[]"));
    }

    public string this[string key]
    {
        get
        {
            if (!Strings.TryGetValue(key, out var pair))
            {
                return key;
            }
            return _language == "ru" ? pair.Russian : pair.English;
        }
    }

    public string Format(string key, params object[] arguments)
    {
        return string.Format(CultureInfo.InvariantCulture, this[key], arguments);
    }
}
