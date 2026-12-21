# Mermaid

~~~mermaid
flowchart LR
    A[Текст] --> B{Проверка}
    B -->|Да| C[Готово]
    B -->|Нет| A
~~~

~~~mermaid
sequenceDiagram
    Alice->>Bob: Hello
    Bob-->>Alice: Привет!
~~~

~~~mermaid
invalid !!!
~~~

![Локальный SVG](media/example.svg)
