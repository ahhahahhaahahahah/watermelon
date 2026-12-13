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
        ["add.quality.best"] = ("Best", "Лучшее"),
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
        ["downloads.show"] = ("Show downloads", "Показать загрузки"),
        ["downloads.hide"] = ("Hide downloads", "Скрыть загрузки"),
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
        ["settings.language.english"] = ("English", "English"),
        ["settings.language.russian"] = ("Русский", "Русский"),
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
        ["settings.cookies_empty"] = ("No cookie jars yet. A download runs without cookies until a jar is collected.", "Куки ещё не собраны. Пока их нет, загрузки идут без куки."),
        ["settings.cookies_none_active"] = ("No jar is selected. A download runs without cookies until a jar is chosen.", "Набор не выбран. Пока он не выбран, загрузки идут без куки."),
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
        ["settings.quick_cap"] = ("Always download at most", "Всегда скачивать не выше"),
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
        ["error.title"] = ("Could not complete the action", "Не удалось выполнить действие"),
        ["error.request.failed"] = ("The request failed. Details are in the log.", "Запрос не выполнен. Подробности в логе."),
        ["error.request.invalid"] = ("The request is not valid.", "Запрос некорректен."),
        ["error.core.disconnected"] = ("Watermelon could not connect to its core. Restart the application.", "Не удалось подключиться к ядру Watermelon. Перезапустите приложение."),
        ["error.core.start"] = ("Watermelon could not start its core. Check the log folder.", "Не удалось запустить ядро Watermelon. Проверьте папку логов."),
        ["error.source.invalid"] = ("The link is not an http or https address.", "Ссылка не похожа на адрес http или https."),
        ["error.source.scheme"] = ("Only http and https links are supported.", "Поддерживаются только ссылки http и https."),
        ["error.source.host"] = ("The link has no site address.", "В ссылке нет адреса сайта."),
        ["error.engine.network"] = ("Could not reach the site. Check your internet connection and proxy.", "Не удалось связаться с сайтом. Проверьте интернет и прокси."),
        ["error.engine.authentication"] = ("The site requires a sign-in. Add cookies in Settings.", "Сайт требует входа. Добавьте куки в настройках."),
        ["error.engine.cookies"] = ("The cookies were rejected or expired. Collect them again.", "Куки не подошли или устарели. Соберите их заново."),
        ["error.engine.rate_limited"] = ("The site is limiting requests. Try again later.", "Сайт ограничивает запросы. Попробуйте позже."),
        ["error.engine.unavailable"] = ("The item is unavailable. It may be deleted or private.", "Элемент недоступен. Возможно, он удалён или скрыт."),
        ["error.engine.geo_blocked"] = ("The item is not available in your region.", "Элемент недоступен в вашем регионе."),
        ["error.engine.live_unsupported"] = ("Live streams are not supported.", "Прямые трансляции не поддерживаются."),
        ["error.engine.disk_full"] = ("There is not enough free space on the disk.", "На диске недостаточно свободного места."),
        ["error.engine.path_invalid"] = ("The output folder cannot be used. Choose another folder in Settings.", "Папка вывода недоступна. Выберите другую папку в настройках."),
        ["error.engine.postprocessing"] = ("The file could not be processed. Check that the tools are installed.", "Не удалось обработать файл. Проверьте, что инструменты установлены."),
        ["error.engine.process_missing"] = ("A download tool is missing. Reinstall the tools in Settings.", "Не хватает инструмента загрузки. Переустановите инструменты в настройках."),
        ["error.engine.unsupported_url"] = ("This site is not supported.", "Этот сайт не поддерживается."),
        ["error.engine.formats_unavailable"] = ("No downloadable stream was found. The item may need a sign-in or another quality.", "Не найдено доступного потока. Возможно, нужен вход или другое качество."),
        ["error.engine.canceled"] = ("The download was canceled.", "Загрузка отменена."),
        ["error.engine.unknown"] = ("The download failed. Details are in the log.", "Загрузка не удалась. Подробности в логе."),
        ["error.engine.install"] = ("The download tools are not installed yet. Watermelon installs them automatically.", "Инструменты загрузки ещё не установлены. Watermelon установит их автоматически."),
        ["error.cookies.missing"] = ("The selected cookie file is gone. The download runs without cookies.", "Выбранный файл куки пропал. Загрузка идёт без куки."),
        ["error.cookies.file"] = ("The cookie file is damaged. Use the Netscape format with seven fields per line.", "Файл куки повреждён. Нужен формат Netscape: семь полей в строке."),
        ["error.cookies.empty"] = ("The cookie file has no cookies.", "В файле куки нет ни одной записи."),
        ["error.cookies.utf8"] = ("The cookie file is not UTF-8 text.", "Файл куки не является текстом UTF-8."),
        ["error.cookies.read"] = ("The cookie file could not be read.", "Не удалось прочитать файл куки."),
        ["error.cookies.browser"] = ("This browser profile returned no cookies. Close the browser and try again.", "Профиль браузера не вернул куки. Закройте браузер и попробуйте снова."),
        ["error.cookies.unsupported"] = ("The active engine cannot read browser cookies. Import a cookie file instead.", "Активный движок не умеет читать куки браузера. Импортируйте файл куки."),
        ["error.cookies.delete"] = ("The cookie jar could not be deleted.", "Не удалось удалить набор куки."),
        ["error.cookies.write"] = ("The cookie jar could not be saved.", "Не удалось сохранить набор куки."),
        ["error.cookies.import"] = ("The cookie file could not be imported.", "Не удалось импортировать файл куки."),
        ["error.proxy.host"] = ("The proxy address is empty.", "Адрес прокси пуст."),
        ["error.proxy.host_invalid"] = ("The proxy address is invalid.", "Адрес прокси некорректен."),
        ["error.proxy.port"] = ("The proxy port must be between 1 and 65535.", "Порт прокси должен быть от 1 до 65535."),
        ["error.proxy.username"] = ("The proxy username is invalid.", "Имя пользователя прокси некорректно."),
        ["error.proxy.password"] = ("A proxy password requires a username.", "Для пароля прокси нужно имя пользователя."),
        ["error.proxy.bypass"] = ("A bypass entry must be a bare host suffix.", "Исключение прокси должно быть именем хоста."),
        ["error.proxy.unreachable"] = ("The proxy did not answer. Check the address and port, or turn the proxy off.", "Прокси не отвечает. Проверьте адрес и порт или выключите прокси."),
        ["error.proxy.auth"] = ("The proxy requires a username and password.", "Прокси требует логин и пароль."),
        ["error.proxy.test"] = ("The proxy test failed. Check the address and port.", "Проверка прокси не удалась. Проверьте адрес и порт."),
        ["error.settings.invalid"] = ("The setting was rejected. Check the value and try again.", "Настройка отклонена. Проверьте значение."),
        ["error.settings.save"] = ("The setting could not be saved.", "Не удалось сохранить настройку."),
        ["error.output.missing"] = ("No output folder is configured.", "Папка вывода не выбрана."),
        ["error.output.invalid"] = ("The output folder cannot be used.", "Папка вывода недоступна."),
        ["error.output.create"] = ("The output folder could not be created.", "Не удалось создать папку вывода."),
        ["error.library.missing"] = ("The library record no longer exists.", "Записи в библиотеке больше нет."),
        ["error.file.missing"] = ("The downloaded file is missing.", "Скачанный файл не найден."),
        ["error.tools.missing"] = ("The download tools are not installed. Open Settings to install them.", "Инструменты загрузки не установлены. Установите их в настройках."),
        ["error.tools.install"] = ("The download tools could not be updated. Check the internet connection.", "Не удалось обновить инструменты. Проверьте подключение к интернету."),
        ["error.updates.check"] = ("Could not check for updates. Check the internet connection.", "Не удалось проверить обновления. Проверьте подключение к интернету."),
        ["error.updates.signature"] = ("The update signature did not match. The download may be tampered with.", "Подпись обновления не совпала. Загрузку могли подменить."),
        ["error.updates.download"] = ("The update could not be downloaded. Check the internet connection.", "Не удалось скачать обновление. Проверьте подключение к интернету."),
        ["error.updates.digest"] = ("The downloaded update is damaged.", "Скачанное обновление повреждено."),
        ["error.updates.format"] = ("The update description is not supported by this build.", "Описание обновления не поддерживается этой версией."),
        ["error.updates.restart"] = ("The update did not finish. Install the latest version manually.", "Обновление не завершилось. Установите последнюю версию вручную."),
        ["error.updates.storage"] = ("The update could not be saved to disk.", "Не удалось сохранить обновление на диск."),
        ["error.logs.open"] = ("The log folder could not be opened.", "Не удалось открыть папку логов."),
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
