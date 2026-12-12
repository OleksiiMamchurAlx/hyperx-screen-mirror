# Передача цветов HyperX Alloy Origins в Windows

Адаптер предназначен для локальной проверки только ревизии `03F0:0591 REV_2122`. Он выбирает ранее подтверждённую коллекцию `MI_03` с HID Usage Page `FF90`, Usage `FF00` и длиной Feature Report 65 байтов. Сведения о родительском USB-устройстве сверяются через Configuration Manager. Метаданные коллекции проверяются через штатный Windows HID API. [Детектор OpenRGB 1.1](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/8e16de27858cf2be6af54a33ce003df74cb9fd3e/Controllers/HyperXKeyboardController/HyperXAlloyOriginsController/HyperXAlloyOriginsControllerDetect.cpp)

Команда `hyperx-usb-output --probe` открывает подходящую коллекцию только для чтения метаданных. Она не выводит идентификатор экземпляра или серийный номер.

Команда `hyperx-usb-output --smoke-volatile-only` требует закрыть известные конкурирующие процессы и получить эксклюзивный дескриптор записи. Она отправляет по восемь красных, зелёных и синих кадров. Вывод `VOLATILE_SMOKE_SUBMITTED` подтверждает возврат API и требует визуального подтверждения подсветки. Утилита прекращает отправку после первой ошибки. Перед очередной передачей проверяется дедлайн, сама синхронная операция Windows HID может завершиться позже дедлайна. Повтор после неизвестного исхода требует новой проверки состояния устройства.

После теста снова откройте NGENUITY, верните рабочее освещение и проверьте обычный ввод. [Привязка живого испытания к SHA‑256](../../evidence/RELEASE_LIVE_BINDING.json)

Команды живой подсветки реализованы в Rust по публичному формату кадра. Адаптер формирует только заголовок живого кадра и девять групп цветов. В нём отсутствуют операции с прошивкой, сохранёнными профилями, макросами, переназначением и чтением клавиш. Никакие фрагменты исходного кода OpenRGB в адаптер не включены. [Контроллер OpenRGB 1.1](https://gitlab.com/CalcProgrammer1/OpenRGB/-/blob/8e16de27858cf2be6af54a33ce003df74cb9fd3e/Controllers/HyperXKeyboardController/HyperXAlloyOriginsController/HyperXAlloyOriginsController.cpp)

Для сборки используется Windows x64 и штатная цепочка Rust MSVC. Зависимости из сети для Cargo не нужны. Команды проверки `cargo test --offline` и `cargo build --release --offline`.
