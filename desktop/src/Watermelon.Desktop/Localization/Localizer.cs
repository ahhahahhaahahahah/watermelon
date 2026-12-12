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
        ["nav.tools"] = ("Tools", "Инструменты"),
        ["nav.settings"] = ("Settings", "Настройки"),
        ["nav.diagnostics"] = ("Diagnostics", "Диагностика"),
        ["add.title"] = ("Add download", "Новая загрузка"),
        ["add.subtitle"] = ("Paste a link, inspect it, choose what to download.", "Вставьте ссылку, проверьте её и выберите, что скачать."),
        ["add.url"] = ("Source URL", "Ссылка на источник"),
        ["add.inspect"] = ("Inspect", "Проверить"),
        ["add.inspecting"] = ("Inspecting...", "Проверка..."),
        ["add.download"] = ("Download", "Скачать"),
        ["add.quality"] = ("Quality", "Качество"),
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
        ["tools.title"] = ("Tools", "Инструменты"),
        ["tools.install"] = ("Install toolchain", "Установить тулчейн"),
        ["tools.check"] = ("Check", "Проверить"),
        ["tools.activate"] = ("Activate", "Активировать"),
        ["tools.remove"] = ("Remove", "Удалить"),
        ["tools.none"] = ("No toolchain installed.", "Тулчейн не установлен."),
        ["tools.installing"] = ("Installing...", "Установка..."),
        ["tools.active"] = ("Active", "Активен"),
        ["tools.healthy"] = ("Healthy", "Исправен"),
        ["tools.capabilities"] = ("Capabilities", "Возможности"),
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
        ["status.toolchain_missing"] = ("Toolchain is not installed", "Тулчейн не установлен"),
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
        ["settings.manifests"] = ("Update manifests", "Манифесты обновлений"),
        ["settings.manifests.toolchain"] = ("Toolchain", "Тулчейн"),
        ["settings.manifests.application"] = ("Application", "Приложение"),
        ["settings.up_to_date"] = ("Up to date", "Актуальная версия"),
        ["diagnostics.core"] = ("Core", "Ядро"),
        ["diagnostics.os"] = ("System", "Система"),
        ["diagnostics.data"] = ("Data folder", "Папка данных"),
        ["diagnostics.database"] = ("Database", "База данных"),
        ["diagnostics.free"] = ("Free disk", "Свободно на диске"),
        ["diagnostics.toolchain"] = ("Toolchain", "Тулчейн"),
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
