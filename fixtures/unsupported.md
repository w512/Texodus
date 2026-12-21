# Inert content

<script>alert("test")</script>

<img src="https://example.invalid/a.png" onerror="alert(1)">

[blocked](javascript:alert%281%29)
[blocked](file:///a)
[blocked](data:text/html,test)
[blocked](custom:noop)

![Remote](https://example.invalid/x.png)
![Vector](media/example.svg)

Дробь $\frac{1}{2}$ и корень $\sqrt{2}$

$$
\sum_{n=1}^{N} n
$$

$$\begin{matrix}a&b\\c&d\end{matrix}$$

Ошибка $\frac{$

~~~mermaid
flowchart LR
  A --> B
~~~

~~~mermaid
sequenceDiagram
  Alice->>Bob: Hello
~~~

~~~mermaid
invalid !!!
~~~
