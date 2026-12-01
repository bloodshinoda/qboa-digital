# Baseline arquitetural — QBoa Digital 3.3-dev

**Branch auditada:** `v3.3-dev`  
**Referência de código:** `e183c1d261e426d2c87ed684bbc3e7d45b41ee85` (build #1024)  
**Arquivo principal auditado:** `src-tauri/src/main.rs` — 3.674 linhas  
**Estado:** inventário estático refeito sobre o HEAD atual; caracterização comportamental ainda parcial.

> Este documento substitui a baseline antiga como referência para o trabalho 3.3. A pasta `f0-baseline-3.2.1` é preservada como registro histórico da etapa anterior.

## 1. Retrato do código

| Indicador | Estado observado |
|---|---:|
| Linhas em `main.rs` | 3.674 |
| Módulos declarados diretamente em `main.rs` | 26 |
| Comandos Tauri definidos diretamente em `main.rs` | 51 |
| Comandos registrados no `generate_handler!` | 52 |
| Comandos registrados e definidos em outro módulo | 1 — `complete_diagnostic::update_complete_diagnostic_report` |
| Linhas em `src/main.js` | 5.030 |
| Listeners Tauri no frontend | 10 |
| Testes unitários em `main.rs` | 23 |
| Testes em `operation_contracts.rs` | 11 |

Os números são uma fotografia estática da referência indicada, não métricas dinâmicas nem afirmação de que toda a suíte foi executada nesta revisão.

## 2. Módulos Rust existentes

Declarados pelo binário em `main.rs` (26 módulos):

- `capability_inventory`
- `cleanup_engine`
- `cleanup_findings`
- `cleanup_progress`
- `complete_diagnostic`
- `cpu_diagnostic`
- `diagnostics`
- `diagnostics_store`
- `gpu_diagnostic`
- `memory_inventory`
- `memory_test`
- `operation_contracts`
- `registry_executor`
- `safety`
- `service_manager`
- `service_profiles`
- `storage_diagnostic`
- `storage_integrity`
- `storage_integrity_executor`
- `system_compat`
- `technical_inventory`
- `technical_inventory_collectors`
- `technical_inventory_storage`
- `task_registry`
- `tweak_profiles`
- `windows_update`

O arquivo `lib.rs` exporta somente `memory_test`, `safety` e `task_registry`. O binário declara novamente os módulos que usa. A propriedade e a fronteira entre crate de biblioteca e binário ainda precisam ser decididas antes de mover módulos; não fazer uma reorganização mecânica de `mod`/`pub mod`.

## 3. Superfície pública Tauri

Os 52 handlers registrados atualmente são:

**Limpeza, preparação e segurança**
- `get_tasks`
- `prepare_cleanup`
- `cancel_cleanup_preparation`
- `run_task`
- `set_shutdown_on_complete`
- `respond_restore_point_failure`
- `get_running_browsers`
- `prepare_browser_cleanup`
- `cancel_task`
- `get_debloat_profile_tasks`
- `create_restore_point`
- `rollback_session`
- `get_session_history`

**Diagnóstico geral e armazenamento**
- `run_diagnostic_check`
- `complete_diagnostic::update_complete_diagnostic_report`
- `get_diagnostic_reports`
- `list_storage_disks`
- `run_storage_diagnostic`
- `get_storage_diagnostic_reports`
- `get_storage_integrity_candidates`
- `run_storage_integrity_check`

**Memória**
- `start_memory_test`
- `get_memory_test_session`
- `cancel_memory_test`
- `get_memory_inventory`

**CPU**
- `get_cpu_inventory`
- `install_pawnio`
- `start_cpu_test`
- `get_cpu_test_session`
- `cancel_cpu_test`
- `get_cpu_diagnostic_reports`

**GPU**
- `get_gpu_inventory`
- `start_gpu_test`
- `get_gpu_test_session`
- `cancel_gpu_test`
- `get_gpu_diagnostic_reports`

**Inventário Técnico, Capacidades e serviços**
- `get_technical_inventory_system_snapshot`
- `get_technical_inventory_firmware_snapshot`
- `get_technical_inventory_cpu_snapshot`
- `get_technical_inventory_storage_snapshot`
- `get_capability_inventory`
- `list_windows_services`
- `manage_windows_service`
- `repair_windows_update`
- `get_service_profile_state`
- `preview_service_profile`
- `apply_service_profile`
- `restore_windows_service_defaults`
- `undo_service_profile_changes`

**Inicialização e desenvolvimento**
- `open_devtools`
- `finish_startup`

Compatibilidade obrigatória durante extrações: manter nomes, argumentos, tipos serializados, retornos, erros observáveis e registro no frontend. Qualquer alteração intencional de API deve ser tratada como mudança separada, não escondida dentro da refatoração.

## 4. Contratos e estado compartilhado observados

- `operation_contracts.rs` define o ciclo de vida específico de limpeza/manutenção, progresso, referências de execução, confirmações, envelope de evento e resultado.
- O próprio módulo declara que diagnósticos mantêm modelos e ciclos de vida próprios. Não unificar os domínios por conveniência.
- `task_registry.rs` concentra catálogo/tipos de tarefas, módulos, categorias, riscos, executores, requisitos e perfis.
- `safety.rs` mantém journal de alterações, snapshots, estado de execução, PID e suporte a cancelamento/rollback.
- `diagnostics_store.rs` persiste laudos de diagnóstico; não confundir essa persistência com o journal de alterações.
- `main.rs` ainda mantém estado global via `OnceLock`, `Mutex` e atomics, além de coordenação de início de operação e preparação de limpeza.
- RAM, CPU e GPU mantêm sessões próprias; armazenamento e diagnóstico geral também possuem fluxos próprios.
- O gate de início e as verificações cruzadas de concorrência estão distribuídos entre `main.rs` e os módulos de sessão. Devem ser caracterizados como um único invariante antes de extração.

## 5. Eventos Tauri observados

O frontend registra onze listeners:

- `qboa-event`
- `qboa-memory-test-progress`
- `qboa-memory-test-state`
- `qboa-memory-test-finished`
- `qboa-cpu-test-progress`
- `qboa-cpu-test-state`
- `qboa-cpu-test-finished`
- `qboa-gpu-test-progress`
- `qboa-gpu-test-state`
- `qboa-gpu-test-finished`
- `qboa-storage-benchmark-progress`

Os eventos de operação usam o envelope `CleanupEventEnvelope`, com `event`, `task_id`, `execution_id`, `message`, `ok`, `progress` e `risk`. Eventos de sessão de hardware usam seus próprios snapshots e identificadores de sessão.

Valores encontrados no emissor de operações incluem `task-started`, `task-output`, `task-progress`, `task-completed`, `task-error`, `task-cancelled`, `restore-point-created`, `restore-point-confirmation-required`, `shutdown-scheduled` e `shutdown-error`. O inventário de eventos deve ser confirmado por testes de contrato e não apenas por busca textual.

## 6. Runtime e composição ainda concentrados em main.rs

O arquivo principal ainda acumula:
- inicialização do Tauri e registro de comandos;
- comandos de múltiplos domínios;
- estado global e gates de concorrência;
- coordenação do ciclo de vida de limpeza/manutenção;
- execução de processos e PowerShell, captura/encaminhamento de saída e monitoramento;
- logging e emissão de eventos;
- partes de inventário, diagnósticos e operações de sistema.

Portanto, o objetivo não é apenas dividir o arquivo em módulos menores. A separação precisa distinguir contratos, estado, runtime de processos, casos de uso/orquestração, adaptadores de plataforma e borda Tauri.

## 7. CI e validação

O workflow `.github/workflows/windows-build.yml` para push/PR em `main` e `v3.3-dev`, além de tags `v*` e execução manual. Ele executa validação JavaScript, autoteste do coletor de armazenamento, `cargo fmt --check`, `cargo test --locked --all-targets` e build Windows. Builds de desenvolvimento incluem DevTools; tags de release não.

Na referência auditada, o GitHub Actions build #1024 concluiu com sucesso: validação JavaScript, oito testes do coletor de armazenamento, `cargo fmt`, suíte Rust e build Windows de desenvolvimento. O empacotamento instalador/portátil também foi concluído. O build de release sem DevTools foi ignorado nesse workflow de branch, portanto não deve ser contado como validação de release.

## 8. Pontos arquiteturais que precisam de decisão

1. Definir a fronteira canônica entre biblioteca e binário: hoje `lib.rs` exporta três módulos e `main.rs` declara 21.
2. Definir o dono do estado global e do gate de exclusão mútua.
3. Definir um Process Runtime reutilizável sem acoplar domínio a `AppHandle`.
4. Definir contratos comuns de execução sem apagar as diferenças entre limpeza e diagnósticos.
5. Manter persistências distintas: journal/snapshots de segurança, laudos gerais e relatórios/sessões de hardware.
6. Preservar integralmente a superfície Tauri e os dez listeners durante a migração.

## 9. Critério de saída desta atualização F0

- [x] Referência de código e branch registradas.
- [x] Inventário estático de módulos, comandos, eventos e arquivos centrais atualizado.
- [x] Divergência entre `lib.rs` e `main.rs` documentada.
- [ ] Matriz de caracterização executada contra esta referência.
- [ ] Testes de contrato adicionados para os invariantes ainda não cobertos.
- [ ] CI verde após a inclusão dos testes.

A F0 documental está atualizada. A liberação para extração de código depende dos itens pendentes, não apenas deste inventário.


## 10. Atualização da auditoria em 2026-11-30

- O coletor SMART/armazenamento foi validado pelo usuário em HDD, SATA SSD, NVMe e USB; esta auditoria não reabre essa frente nem solicita nova coleta.
- A fundação do Inventário Técnico já possui modelos, validação/serialização e coletores parciais para sistema, CPU, firmware e armazenamento. Existem quatro comandos de snapshot registrados; isso não equivale à coleta orquestrada das doze categorias nem à experiência completa de inventário.
- C08 possui três testes nomeados no `main.rs`: disputa concorrente, operação em cancelamento e liberação após estado terminal. Eles cobrem o `SafetyManager`/gate em nível unitário, mas ainda não demonstram sozinhos todas as combinações reais entre sessões RAM, CPU, GPU, armazenamento e limpeza. Classificação: parcial, não pendência em branco nem contrato totalmente fechado.
- Os testes encontrados em `main.rs` somam 23; `operation_contracts.rs` mantém 11 testes conforme inventário anterior. Os testes Windows específicos e a suíte completa precisam ser avaliados por contrato, não inferidos apenas pela aprovação do build.
- O branch build #1024 passou; builds #1021–#1023 falharam antes dele e #1024 é o HEAD atual aprovado. A falha histórica não deve ser confundida com estado atual.
