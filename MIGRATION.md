# Migração do Kubescope para Rust: onde paramos

Branch `feat/rust-core` (PR draft #51), nos repositórios do app, `kubescope-sdk` e `kubescope-gabi`.
Última atualização: 2026-12-18.

## Decisões já tomadas

- App renomeado **Kubescope Next** (comando `kubescope-next`, pasta de configuração `kubescope-next`), versão **3.0.0**.
- SDK Rust `kubescope-sdk` na versão **2.0.0**; Gabi Rust na **2.0.0**.
- Tudo de Python vira Rust, SDK e extensões inclusos. O código Python fica como referência e não é apagado nesta branch.
- Todas as funcionalidades e o visual são mantidos. A UI continua Qt, reaproveitando os `.ui`, temas, `languages/*.json` e assets. egui, Slint e Tauri estão descartados.
- Extensões funcionam como hoje (descoberta, manifesto, contribuições, instalar/habilitar, configurações). Cada extensão é um crate `cdylib` carregado em processo, sem sandbox, contra o crate `kubescope-sdk`. No manifesto, `entry = "biblioteca:funcao"` (por exemplo `kubescope_gabi:activate`).
- Addons de nuvem (EKS, AKS, GKE) ficam por último.
- Dependências sempre na última versão (só pré-lançamentos ficam de fora). Dependências de produção, dev e test sempre separadas.
- Sem `# noqa` nem `#[allow]`: corrigir o lint. Sem co-autor e sem linha "Generated with Claude". Changelog não é atualizado por commit nesta branch. Falar só em pt-BR.
- Workflows não rodam em PR draft.
- O contexto é entregue à extensão como `Arc<dyn Context>` (`Context: Send + Sync`), para que o que ela registra (comandos, atalhos) guarde o contexto. O `close()` da sessão tem de soltar tudo o que a extensão registrou antes de a biblioteca ser descarregada.

## Pronto

**App** (`src/kubescope/core`, crate `kubescope-core`, mais `tools/dev`)
- Módulos portados: about, ansi, app, archive, changelog, cli, cli_cluster, client, commands, config, crashreport, diagnostics, errors, forwards, highlight, i18n, ini, integrations, kubeconfig, loader, login, logs, manifest, notices, overview, paths, pods, replacement, resources, rows, search, settings, shortcuts, store, theme, updates, writes.
- Programa `kubescope-next` (`--version`, `info`, `cleanup`, `check-update`, `update`, comandos de cluster). Abrir a janela ainda não existe.
- Extensões: manifesto, arquivo zip, store (instalar, desinstalar, link) e loader (`libloading`, confere o ABI).
- `make dev` roda o app, liga as extensões vizinhas e reinicia a cada mudança.
- Testes de paridade com o Python (golden): i18n, tema, integrações, configurações, atualizações, highlight, assistentes, loader.
- Ferramentas: nextest, llvm-cov, cargo-deny, rustdoc, clippy com lints do workspace, rustfmt, hooks do pre-commit, CI e release em Rust, Dockerfile, dependabot em cargo, VS Code (workspace e `.vscode/`).

**SDK** (`src/kubescope-sdk`): ansi (movido do app), catálogo de tipos e views, format_cpu/format_memory, contribuições, contexto, erros, eventos, modelos, quantity, redact, paths, programs, `export_extension!`, ProbeContext de testes. Mesmas ferramentas e workflows do app.

**Gabi** (`src/kubescope-gabi`): attachments, history, settings, usage, runner, Claude Code, Codex, actions, knowledge, dispatch, executor, session, cli (`chat` e `assistant`) e `extension` (exporta `activate`, ABI conferida). Paridade com o Python por golden (assistentes, actions, knowledge). Mesmas ferramentas e workflows do app. Falta só a parte de janela (controller, tab, settings_panel).

## Última verificação (2026-12-17)

`make lint`, `make test` e `make deny` passam nos três repositórios: app 219 testes, SDK 21, Gabi 59. A cobertura (`make coverage`) nunca foi medida: fica com você.
Commits mais recentes: app `605a4a6`, SDK `66640c5`, Gabi `31ea3a6`.

## Próximos passos (em ordem)

1. **Gabi (janela):** controller, tab e settings_panel, junto com a camada Qt. O `activate` já está exportado; falta verificar o carregamento de ponta a ponta quando o app tiver o `Session` (host de extensões). O gerador de fixtures já usa `sort_keys=True`.
2. **`tools/dev`:** compilar as extensões Rust vizinhas e usar o SDK vizinho em vez do pinado no git.
3. **App, módulos que faltam:** Helm releases, utils (fontes, instância única, selfupdate, partes do json_view), plugin_updates, `screen`, host de extensões (implementação do `Context`/`Session`, registries, github, updates), configuração de logs no `main.rs`.
4. **SDK:** traits `Ui` e `Components` (junto com a camada Qt); mover `NodeInfo` e `ClusterOverview` do core para o SDK; ansi, i18n e timezone se forem necessários.
5. **Qt:** pesquisar Qt Bridges (você citou a doc do Qt) contra cxx-qt antes de começar; depois views, diálogos e janela, reaproveitando os 8 arquivos `.ui`.
6. **Outras extensões:** aws, search, themes, notifications, ext-custom-resources, ext-plugins. Criar a `feat/rust-core` em cada uma ao editar.
7. **Addons de nuvem** por último.
8. **Fechamento:** empacotamento e instaladores quando houver janela; limpar a documentação quando o Python sair; reativar o badge de cobertura; recalcular o hash de conteúdo da tag que o Gabi publicava (o app só instala a extensão recomendada se o hash bater).

## Decisão da UI (2026-12-18)

**cxx-qt (KDAB) 0.10 + camada fina em C++ para os widgets.** Qt Bridges descartado (só QML, preview técnico). Protótipo (fora do repo) validado: `log_tab.ui` real via `uic -g cpp`, closure Rust no `clicked`, e um `QWidget` em Rust com `paintEvent` (barra a 70%). Detalhes e armadilhas na memória `project_rust-migration.md`.

**Feito:** crate `src/kubescope/ui_qt` (`kubescope-ui`; a pasta `ui` guarda os `.ui`): o `build.rs` roda o `uic` (achado via `qmake6`) nos 8 `.ui`, troca o include promovido `kubescope.views.widgets` por `kubescope/views/widgets.h` e compila a camada C++ (`StatusBar` em C++, `pages.cpp`). Teste offscreen: os 8 formulários abrem. Notas: o lib precisa de `cxx_qt::init_crate!` (do crate e do `cxx_qt_lib`) e `use cxx_qt_lib as _;`; o `QApplication` é vazado de propósito (destruir no exit derruba o Qt).

**CI/Docker:** `ci.yml` e `release.yml` instalam o Qt 6.8 (`jurplel/install-qt-action`) e testam com `QT_QPA_PLATFORM=offscreen`; o `Dockerfile` instala `qt6-base-dev` (Qt 6.2 no Ubuntu 22.04). Nada disso rodou no GitHub nem no Docker ainda; `make lint` local passou.

**Tema (parcial):** `kubescope_ui::apply_palette(roles, disabled)` (Fusion + paleta + cursor de mão nos botões, igual ao `apply_theme` do Python) e `set_stylesheet`; testado offscreen. O app ainda precisa ligar isso ao `Themes::palette()` / `themed_stylesheet()` do core (o crate de UI não depende do core de propósito).

**Janela (esqueleto):** `kubescope-next` sem argumentos abre o `main_window.ui` real com o tema das configurações (`Themes::palette()` do core → `apply_palette`); `KUBESCOPE_RESOURCES` indica a pasta de temas/idiomas (padrão: a árvore do código). `KUBESCOPE_PICTURE=arquivo.png` desenha a janela num arquivo e sai (usado em teste/screenshot). Verificado por screenshot offscreen: layout, barra lateral e tema escuro aparecem; o QSS do formulário já é aplicado recolorido (`window_style::stylesheet` no core: tema, tamanho do texto e as imagens pequenas — chevron, check, close, sort, divisor — desenhadas em C++ por `write_icon`; `MainWindow` do crate de UI é um tipo C++ opaco). Ícones de navegação e dos botões portados (`nav_icon` em `ui_qt/cpp/icons.cpp`, todas as formas do `_nav_icon`; `window_style::set_icons` aplica nos botões do menu, de recarregar, pods/detalhes/logs). Navegação: `kubescope_ui::navigation` (tabela botão→página, seções que dobram) e `MainWindow::wire_navigation`: clicar em um botão do menu troca a página do `QStackedWidget` e deixa só ele marcado; Workloads/Network/Config dobram seus submenus (começam dobrados, sem animação ainda). Testado clicando. Corrigido o espaço vazio da barra lateral (faltava um stretch no fim do layout do menu; testado por geometria). Páginas: os hosts do stack recebem seus formulários (Overview dentro de um `QScrollArea`, como no Python; Workloads overview, Forwards, Viewer e Settings direto no host); Node Groups começa escondido e cada página mostra só o seu botão de recarregar. Verificado por screenshot (cards do Overview com os valores de exemplo do `.ui`). Dados (primitivas prontas, ligação ainda não): `core::overview_view::render` calcula textos e barras do Overview (mesmas contas do Python; 6 testes); no crate de UI, `set_text`/`set_bar`/`set_choices`, `watch_events` (clique nos botões de recarregar e escolha do contexto chegam ao handler de `inbox::on_event`) e `inbox::post` (trabalho de outras threads roda na thread da janela; testado). A ponte C++→Rust usa `extern "C"` com `#[unsafe(no_mangle)]`, porque o cxx-qt não gerou os cabeçalhos de `extern "Rust"` neste crate. **Ligado (2026-12-18):** o app lê os contextos do kubeconfig para o seletor (abre no atual), pede `cluster_overview` ao tokio ao abrir, ao trocar de contexto e ao recarregar, e mostra o resultado na thread da janela (`core::overview_page`, com um `View` falso nos testes). Nomes que várias páginas repetem (`noticeLabel`) são buscados como `host/nome`. Verificado ponta a ponta só até o erro (kubeconfig de teste com servidor inexistente: o erro aparece sob os cards); **dados de um cluster real ainda não verificados**. **Paridade visual (comparação lado a lado com o Python, 2026-12-18):** feito — logo, engrenagem, ponto de saúde (verde/vermelho/âmbar), ícone do menu lateral, banner vermelho de erro com Detalhes/Dispensar (`core::banner`, texto amigável via `describe_error`; o erro do cliente Rust "client error (Connect)" agora é "Cluster unreachable"), título/subtítulo por página (`core::page_titles`), cards com "—" antes da resposta, submenus abertos com animação e setas (chevrons), entradas do menu cortadas na largura do menu. **Rodapé feito:** selo READ-ONLY/WRITE MODE (`AccessBadge` em C++), ícone de atualização (estado idle), versão. **Moldura própria feita** (`WindowFrame` em C++: arrastar pela barra, borda de redimensionar, cantos arredondados com compositor ou máscara; o código nativo do Windows `WM_NCHITTEST` não foi portado, usa `startSystemResize`; não testado fora do offscreen). **Ainda diferente do Python:** sino de notificações, painéis "Cluster info"/"Networking" abaixo dos cards, página Settings (hoje o formulário vazio), seção Monitoring que dobra, tabela de recursos, fonte/escala. Pendente: banners e visibilidade restante, títulos das páginas (precisam do i18n), dados reais. Faltam os ícones dos botões criados em código (escrita, extensões), o ícone de atualização, a visibilidade dos itens do menu (hoje aparecem vazios), conteúdo das páginas e ligações. Testes Qt do crate ficam em `tests/qt.rs` com `harness = false` (Qt exige a thread principal; na thread de teste o `show()` travava).

**Falta:** QSS por tela, janela principal, páginas, demais widgets de `views/widgets.py`.

## Não verificado ainda

Login real em nuvem, CI no Windows e no macOS, o Docker depois das últimas mudanças, a consulta real à API do GitHub, o código de `winreg` no Windows, `make dev` com o SDK vizinho, e os workflows novos do SDK e do Gabi no GitHub.

## Como retomar

```sh
cd ~/Workspace/dco/kubescope && git switch feat/rust-core
nice -n 19 make lint && nice -n 19 make test && make deny   # um de cada vez
make dev                                                    # roda o app e as extensões vizinhas
```

Depois de cada push no SDK, rodar `cargo update -p kubescope-sdk --precise <sha-completo>` no app e no Gabi.

## Efeito de carregamento das tabelas

Portado `LoadingShimmer` (barras cinzas com faixa de luz, e mensagem de tabela vazia) em C++ (`views/loading_shimmer.*`), exposto como `set_shimmer`/`set_loading`/`set_empty_message`/`is_loading`. Ainda não ligado a nenhuma lista (as tabelas de recursos ainda não existem em Rust). Também entraram os primitivos da página Settings (`set_checked`, `is_checked`, `set_combo`, `combo_value`, evento `save`); o `settings_page.rs` do core ainda falta.

## Settings (aba General)

`settings_page.rs` carrega/salva as caixas e combos (idioma, tema, tamanho do texto, bandeja, terminal, fuso) pelo `Form`; evento `save` ligado em `main.rs`. Ao salvar, `apply_look` reaplica paleta, QSS, ícones, moldura e selo (não testado clicando em Save de verdade). Falta a lista de terminais instalados.

A aba Kube das Settings (tabela de contextos com apelido/namespace/conectado e lista de kubeconfigs) carrega e salva via `set_table`/`set_list`. Não vista em screenshot; tabela de login (`loginTable`) e botões Add/Remove ainda não ligados.

Botões Add/Remove de kubeconfig e login (C++ `wire_settings`, com QFileDialog) e a tabela de login (carrega/salva) ligados. Não clicados de verdade.

Aba Shortcuts: tabela com os 14 atalhos editáveis (texto, não o editor de teclas do Qt) e os 3 fixos; salvar recusa tecla repetida; botão de reset repõe os padrões. Falta o editor de teclas (QKeySequenceEdit), as linhas fixas ainda são editáveis na célula (ignoradas ao salvar), e atalhos de extensões.

## Listas de recursos (primeira versão)

`list_page.rs`: Pods, as 7 listas de workloads (Deployments…CronJobs) e as 18 listas genéricas (Services, ConfigMaps, Secrets, Events…) leem `cluster_resources` ao abrir a página pelo menu, mostram as barras de carregamento, as linhas (NOME, colunas do tipo, IDADE) ou o motivo da tabela vazia, e o resumo "N of N". Só verificado no caminho de erro (cluster falso inalcançável); **linhas reais nunca vistas**. Faltam: Pods/Deployments/StatefulSets/DaemonSets/ReplicaSets/RC/Jobs/CronJobs (outros leitores), filtro, combo de namespace, ordenação, seleção/detalhes, colunas escondidas.

## Menu lateral, abas das Settings, spinner e contextos

Menu lateral: arrastar a borda muda a largura (salva em `sidebar_width`, duplo clique volta a 240), o botão do cabeçalho esconde/mostra com animação de 220 ms (salva `sidebar_collapsed`). Abas das Settings (General/Kube/Shortcuts/Integrations/Extensions) trocam os cartões. Botões de reload giram enquanto carregam e ficam verdes com um tique ao terminar bem. Contextos desconectados saem da caixa; o último contexto é reaberto quando "lembrar" está ligado. Primeira coluna das tabelas agora pode ser redimensionada. Não verificado com a janela real (só offscreen e testes). Ainda faltam muitas funções do original (ver lista de pendências).

Contexto sem login: falha do programa de login do kubeconfig ("auth exec command ... failed with status") agora é reconhecida como autenticação (banner "Authentication failed...", ponto âmbar), o botão Sign in aparece com o texto do original e roda o login (`aws sso login`...) e recarrega. O fluxo interativo (chaves de acesso, terminal próprio) e a execução real do login não foram testados.

## Extensões no app (host)

- `core/src/host.rs`: `AppSession` dá a cada extensão o cluster, a conta AWS (só comandos de leitura do `aws`), as mudanças (só com o modo de escrita), as configurações e o registro de páginas/painéis/comandos; permissões checadas pelo manifesto.
- O app carrega as extensões instaladas (e as ligadas por `make dev`, que agora também faz `cargo build` nas pastas Rust irmãs) e põe as páginas no menu lateral sob o título da seção (AWS → RDS · Instances), mostradas na tabela da lista.
- Verificado: Gabi e AWS carregam (offscreen) e a entrada da AWS abre a página. Não verificado: linhas reais do RDS, Gabi com painel de chat (falta o `ChatPanel` na Gabi e o painel Qt), `visible` das páginas por contexto, outras extensões (ainda sem versão Rust).
- Listas: seleção múltipla com Ctrl/Shift; as caixas de marcar da coluna e a barra de ações em massa ainda faltam.
- Carregamento: visão geral e listas param o shimmer em 45 s com mensagem de erro.

- Chat da Gabi: botão redondo no canto inferior direito (como no original) abre um painel; as mensagens vão para `ChatPanel.ask` da extensão (mesma conversa do terminal, só leitura do cluster; mudanças ainda só pelo terminal; o consentimento é dado uma vez no terminal). Não verificado: resposta real do assistente.
- O ABI das extensões agora inclui o `layout` do SDK: uma biblioteca antiga é recusada em vez de travar.
- Ainda diferente do original: grupo RDS com ícone e linha vertical. O sino, Plugins e Custom Resources vêm das extensões notifications, plugins e custom-resources (a portar), não do núcleo. Os grupos Workloads/Network/Config agora começam fechados.
- "Pin to the top": menu de botão direito nas entradas do menu (Pin/Unpin), abas fixadas na barra do topo (× e botão direito Close/Close all), guardadas em `pinned_views` como no original. Verificado offscreen só o desenho das abas; clique real, arrastar para reordenar e destaque da aba ativa não.
- Logs de um pod: o botão Logs abre as últimas 500 linhas do primeiro container na página do visualizador. Não verificado contra um cluster real; faltam escolher container, seguir (follow), buscar e a janela de logs própria.
- Visão geral: cartões "Cluster info" e "Networking" do EKS (via `aws eks describe-cluster`, só para contextos EKS), números que contam até o valor e barras que crescem (750 ms, como o `motion.py`). Selects não mudam mais com a roda do mouse (`WheelGuard`). Não verificado com um cluster EKS real; os cartões só aparecem se o `aws` responder.
- Settings › Extensions: lista as extensões instaladas com versão, descrição e se carregaram (ou o erro). Instalar de pasta/repositório, ativar/desativar e remover ainda não funcionam. Não vi a seção numa captura.
- Ação de linha: botão direito numa linha da lista abre Details e as ações da página (Logs do pod; Logs da instância RDS, o último arquivo de log). O chat da Gabi desenha markdown. Falta: forward SSM, escolher arquivo de log, busca com Aa/regex na página RDS, banner de erro da página.
