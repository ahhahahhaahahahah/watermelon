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
        ["add.title"] = ("Add download", "Новая загрузка"),
        ["add.subtitle"] = ("Paste a link and choose how to download it.", "Вставьте ссылку и выберите, как её скачать."),
        ["add.url"] = ("Source URL", "Ссылка на источник"),
        ["add.quick"] = ("Download now", "Скачать сразу"),
        ["add.configure"] = ("Set options", "Задать параметры"),
        ["add.preparing"] = ("Preparing download...", "Подготовка загрузки..."),
        ["add.inspecting"] = ("Inspecting...", "Проверка..."),
        ["add.probe_finished"] = ("Inspection complete", "Проверка завершена"),
        ["add.found"] = ("Found: {0}", "Найдено: {0}"),
        ["add.queued"] = ("Queued", "Добавлено в очередь"),
        ["add.download"] = ("Download", "Скачать"),
        ["add.quality"] = ("Quality", "Качество"),
        ["add.audio_format"] = ("Audio format", "Формат аудио"),
        ["add.quality_hint"] = ("Playlists download the best available quality per item when no concrete height is offered.", "Для плейлистов скачивается лучшее доступное качество каждого элемента, если конкретное разрешение недоступно."),
        ["add.audio"] = ("Audio only", "Только аудио"),
        ["add.no_ads"] = ("No ads", "Без рекламы"),
        ["add.items"] = ("Items", "Элементы"),
        ["add.select_all"] = ("Select all", "Выбрать все"),
        ["add.select_none"] = ("Select none", "Снять выбор"),
        ["add.nothing"] = ("Nothing found yet.", "Пока ничего не найдено."),
        ["add.already_downloaded"] = ("already downloaded", "уже скачано"),
        ["downloads.title"] = ("Downloads", "Загрузки"),
        ["downloads.eta"] = ("~{0} left", "~{0} осталось"),
        ["downloads.pause"] = ("Pause", "Пауза"),
        ["downloads.resume"] = ("Resume", "Продолжить"),
        ["downloads.cancel"] = ("Cancel", "Отменить"),
        ["downloads.remove"] = ("Remove", "Убрать"),
        ["settings.title"] = ("Settings", "Настройки"),
        ["settings.appearance"] = ("Appearance", "Внешний вид"),
        ["settings.theme"] = ("Theme", "Тема"),
        ["settings.language"] = ("Language", "Язык"),
        ["settings.theme.system"] = ("System", "Системная"),
        ["settings.theme.light"] = ("Light", "Светлая"),
        ["settings.theme.dark"] = ("Dark", "Тёмная"),
        ["settings.language.system"] = ("System", "Системный"),
        ["settings.language.english"] = ("English", "Английский"),
        ["settings.language.russian"] = ("Russian", "Русский"),
        ["settings.output_root"] = ("Output folder", "Папка вывода"),
        ["settings.change_folder"] = ("Change folder", "Изменить папку"),
        ["settings.autostart"] = ("Start with Windows", "Запускать с Windows"),
        ["settings.proxy"] = ("Proxy", "Прокси"),
        ["settings.proxy_username"] = ("Username", "Пользователь"),
        ["settings.proxy_password"] = ("Password", "Пароль"),
        ["settings.proxy_clear"] = ("Clear the stored password", "Удалить сохранённый пароль"),
        ["settings.proxy_bypass"] = ("Bypass hosts, comma separated", "Исключения, через запятую"),
        ["settings.proxy_test"] = ("Test proxy", "Проверить прокси"),
        ["settings.proxy_ok"] = ("Connected in {0} ms", "Подключение за {0} мс"),
        ["settings.proxy_failed"] = ("Proxy test failed", "Проверка прокси не удалась"),
        ["settings.impersonate"] = ("Browser impersonation (optional)", "Имитация браузера (необязательно)"),
        ["settings.cookies"] = ("Cookies", "Куки"),
        ["settings.cookies_collect"] = ("Collect from browser", "Собрать из браузера"),
        ["settings.cookies_import"] = ("Import file", "Импорт файла"),
        ["settings.cookies_path"] = ("Netscape cookie file", "Файл куки Netscape"),
        ["settings.cookies_profile"] = ("Profile (optional)", "Профиль (необязательно)"),
        ["settings.cookies_use"] = ("Use", "Использовать"),
        ["settings.cookies_delete"] = ("Delete", "Удалить"),
        ["settings.cookies_empty"] = ("No cookie jars yet.", "Куки ещё не собраны."),
        ["settings.cookies_active"] = ("Active", "Активен"),
        ["settings.cookies_count"] = ("{0} cookies", "{0} куки"),
        ["settings.other"] = ("Other", "Другое"),
        ["settings.logs"] = ("Logs", "Логи"),
        ["settings.logs_open"] = ("Open log folder", "Открыть папку логов"),
        ["settings.updates"] = ("Updates", "Обновления"),
        ["settings.update_check"] = ("Check for updates", "Проверить обновления"),
        ["settings.update_hint"] = ("Updates are installed as soon as they are found.", "Обновления устанавливаются сразу после обнаружения."),
        ["settings.update_installed"] = ("Watermelon {0} is installed", "Установлен Watermelon {0} версии"),
        ["settings.update_app_available"] = ("Application {0} -> {1}", "Приложение {0} -> {1}"),
        ["settings.update_app_error"] = ("Application update failed: {0}", "Ошибка обновления приложения: {0}"),
        ["settings.update_tools_available"] = ("Tools update: {0}", "Обновление инструментов: {0}"),
        ["settings.update_tools_missing"] = ("Tools are not installed", "Инструменты не установлены"),
        ["settings.update_tools_error"] = ("Tools update failed: {0}", "Ошибка обновления инструментов: {0}"),
        ["settings.quick"] = ("Download now", "Скачать сразу"),
        ["settings.quick_fixed"] = ("Always download at", "Всегда скачивать в качестве"),
        ["settings.quick_remove_ads"] = ("Always remove ads (SponsorBlock)", "Всегда вырезать рекламу (SponsorBlock)"),
        ["status.reconnecting"] = ("The core is not reachable; reconnecting...", "Нет связи с ядром; переподключение..."),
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
        ["common.copy"] = ("Copy", "Копировать"),
        ["common.back"] = ("Back", "Назад"),
        ["common.close"] = ("Close", "Закрыть"),
        ["update.applying"] = ("Updating Watermelon", "Обновляем Watermelon"),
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
