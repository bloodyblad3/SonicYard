<h1><img src="assets/sonicyard.png" width="32" height="32" alt="" style="vertical-align: middle"> SonicYard</h1>

<a href="README.md">🇷🇺 Русский</a> | <a href="README.en.md">🇬🇧 English</a>

SonicYard показывает в Discord трек из Яндекс Музыки и работает в фоновом режиме из системного трея Windows.

## Возможности

- Название, исполнитель и позиция трека берутся из Windows SMTC.
- Во время паузы Discord сохраняет замороженный таймкод. Через пять минут без возобновления трека статус очищается.
- Обложка ищется в Яндекс Музыке, Deezer и iTunes; если совпадение не найдено, используется обложка SMTC.
- Запуск с Windows включается и выключается из меню трея.
- Приложение не открывает окно консоли.

## Как работает

1. SonicYard читает текущую сессию Яндекс Музыки через Windows SMTC.
2. Находит обложку в музыкальных каталогах или берёт её из SMTC.
3. Отправляет статус в запущенный Discord через локальный IPC.

## Установка

Скачайте [`sonicyard.exe` из последнего релиза](https://github.com/bloodyblad3/SonicYard/releases/latest). Для сборки на Windows установите Rust и выполните:

```powershell
cargo build --release
```

Исполняемый файл будет в `target/release/sonicyard.exe`.

## Настройки

В сборку встроен Discord Application ID `1574187356003635310`. Свой ID можно взять в [Discord Developer Portal](https://discord.com/developers/applications) и передать аргументом:

```powershell
.\target\release\sonicyard.exe --discord-app-id 123456789012345678
```

Либо задайте `SONICYARD_DISCORD_APP_ID`. Discord должен быть запущен.

Флаг `--no-share-cover` отключает внешние запросы за обложкой и загрузку на `imgdb.io`. Флаг `--no-share-button` убирает кнопку поиска в Яндекс Музыке.

## Автозапуск

Откройте контекстное меню значка SonicYard и выберите **Run with Windows**. Галочка показывает состояние автозапуска. Повторный выбор удаляет запись из `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Потребление ресурсов

Измерено на release-сборке `0.1.1` в Windows 10 Pro 22H2 (сборка 19045), 22 декабря 2026 года. PowerShell `Get-Process`: 30 выборок с интервалом 1 с. RAM — working set процесса SonicYard; CPU — разница накопленного CPU-времени за 30 с. Нагрузка CPU нормализована на 12 логических процессоров.

| Состояние | RAM, среднее / максимум | CPU-время / средняя загрузка |
| --- | ---: | ---: |
| Трек играет | 18,12 / 18,17 МиБ | 0,0156 с / 0,004% системы |
| Трек на паузе | 18,12 / 18,20 МиБ | 0,0156 с / 0,004% системы |

Измерялся только SonicYard; память и CPU Discord и Яндекс Музыки не включены.

## Ограничения и приватность

- Требуются Windows 10 1809 или новее и запущенный Discord.
- Обычные вкладки браузеров не поддерживаются: SMTC не указывает, какой сайт воспроизводит звук.
- Для поиска обложки название и исполнитель отправляются в API музыкальных каталогов. При необходимости обложка SMTC загружается на публичный `imgdb.io`; это отключается флагом `--no-share-cover`.
- Кнопка поиска открывает результаты Яндекс Музыки, точное совпадение не гарантируется.

## Лицензия

```text
MIT License

Copyright (c) 2026 bloodyblad3

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
