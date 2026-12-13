# Roadmap du RAG multi-dépôt

## Objectif utilisateur

Un développeur ajoute un dépôt, choisit une révision et pose une question. Tout fichier texte admissible doit pouvoir être trouvé et cité, même si l’outil ne connaît ni son extension ni son langage. Le produit indique quelle révision et quelles sources ont été consultées. L’analyse syntaxique enrichit les réponses quand elle est disponible. Une absence d’analyseur, d’historique ou de données CI ne doit pas fermer la recherche sur le code courant.

Aujourd’hui le connecteur de code courant utilise GitHub. Il lit des fichiers texte UTF-8 d’au plus 256 Kio et écarte notamment NUL et pointeurs Git LFS. Un dépôt peut donc être ajouté avec une couverture partielle. La qualité des réponses sur un dépôt inconnu et la diversité des hébergeurs sont deux objectifs à qualifier séparément. [Admission des blobs](../backend/server/src/adapters/outbound/github/current.rs)

## Base de référence

Le [parcours Rust](../ARCHITECTURE.md#repository-question-answering) prend la question originale, recherche les passages, constitue le contexte sous contrainte de tokens, génère un brouillon et vérifie les citations sur la révision consultée. Les extensions peuvent fournir des preuves localisées. Une formulation du benchmark ne doit jamais dicter la réponse, choisir une consigne particulière ou assouplir les citations.

Le [test Git local](../backend/server/tests/github/git_fetch.rs) exerce la route publique sur un fichier sans extension et vérifie la citation directement dans le commit. Son worker contrôlé permet de contrôler la provenance et le refus d’une citation inventée. Il ne mesure pas la qualité du modèle.

### Comment juger la prochaine modification

Geler la révision, le modèle, le profil vectoriel, le budget, la langue, les questions et les faits nécessaires avant le premier essai. Garder des dépôts entiers à l’écart du développement. Comparer BM25 et hybride sur les mêmes cas, en distinguant les parcours spécialisés. Conserver les contrôles où les sources ne permettent pas de répondre.

| Étape | Mesure par fait attendu |
|---|---|
| Publication | Présence du fichier et des octets sur la bonne révision |
| Recherche | Premier rang contenant la preuve et couverture à 5 et 20 |
| Contexte | Preuve encore visible dans les passages effectivement admis |
| Génération | Fait correct, omis ou contredit dans le brouillon |
| Publication de la réponse | Fait transmis, citation exacte et justification suffisante, ou motif de refus |

Attribuer chaque perte à la première étape défaillante. Comparer aussi les réponses fausses publiées, les abstentions et la latence. Réserver les cas déjà étudiés au diagnostic et aux régressions.

## Frontières à tenir

| Propriétaire | Entrée → sortie | Responsabilité |
|---|---|---|
| Connecteur et index | dépôt autorisé, révision → texte épinglé, chemin, plages | Acquérir et publier le texte, expliciter les limites de couverture. L’extension ne conditionne pas l’admission textuelle. |
| Analyse de langage | texte épinglé → faits localisés lorsqu’ils sont disponibles | Déclarations, appels, gardes, retours. Une analyse ambiguë laisse les candidats lexicaux disponibles. |
| Recherche et contexte | question, passages et faits → passages admis avec plages | Combiner les candidats, respecter le budget, décider des fenêtres. Conserver l’origine et les offsets de ce qui entre réellement dans le prompt. |
| Lecteurs Git, CI et documentation | demande de preuve → données propres à la source | Identifier le hunk, la tentative ou le paragraphe ; pour une tentative CI, fournir le champ observé. Le cœur peut ensuite vérifier sa pertinence pour la question. |
| Génération, revue, publication | prompt → brouillon → verdict → réponse et citations | Pouvoir expliquer la première étape où disparaît un fait. Le validateur vérifie les octets et la révision. La vérification sémantique peut échouer même avec des plages exactes. |

Le parcours textuel est le socle. Préférer une fonction de domaine pure pour une seule implémentation. Introduire une stratégie interchangeable quand deux implémentations fournissent réellement la même capacité. [Inventaire historique](rag-heuristics.md)

## Séquence de livraison

| Lot | Livrable et propriétaire | Condition de sortie observable |
|---|---|---|
| 1 · Garantir l’entrée textuelle | Connecteur et recherche. Protéger l’ajout d’un fichier sans extension et d’une extension inconnue par le chemin Git → publication → API de recherche. | Une recherche trouve le bon fichier et le lien pointe vers le commit publié. Un symbole sans analyseur garde son classement lexical. |
| 2 · Séparer stockage et langage | Analyse de langage et recherche. Extraire de SQLite la reconnaissance de déclarations et la logique syntaxique des méthodes Java. | Les cas connus conservent leur ordre, la résolution ambiguë garde son repli, les requêtes restent bornées et isolées par dépôt et révision. |
| 3 · Construire et suivre la preuve | Équipe du contexte et de l’inférence. Centraliser la provenance des fenêtres de code et distinguer les étapes réellement observées de la génération. | Des lignes Unicode et des sous-fenêtres restent citables au bon offset. Inspect permet d’attribuer une disparition au brouillon, à la revue ou à la réparation quand ces étapes ont eu lieu. |
| 4 · Rendre les lecteurs indépendants | Commencer par les champs observés GitHub Actions du checkout sélectionné. Étendre ensuite aux sections Markdown, aux comparaisons Git et aux capacités garde/retour/appel qui le justifient. | Le lecteur renvoie un fait épinglé ou une absence. Un champ absent ne se transforme pas en valeur configurée. Aucune branche métier ne dépend de l’identité du dépôt. |
| 5 · Qualifier le transfert | Qualification headless après stabilisation des lots 1–4. Figer questions, révisions et critères avant de consulter les traces. | Publier un avant/après apparié par dépôt et par question avec Qwen constant. Couvrir langage connu, langage inédit, dépôt polyglotte, code sans extension, monorepo de grande taille, preuve absente ; inclure symbole nommé et symptôme seul. Vérifier quelles capacités se sont activées. |
| 6 · Étendre l’onboarding | Si l’objectif inclut les dépôts hors GitHub, réutiliser le contrat de publication sur un checkout Git local ; qualifier ensuite un second hébergeur selon le besoin produit. | Le même commit importé de deux origines donne les mêmes chemins, octets et plages de preuve. Les identités privées, permissions et liens d’ouverture restent propres à chaque origine. |

Les lots 1–3 peuvent avancer en parallèle sur le contrat actuel. L’adoption d’autres lecteurs dépend de la traçabilité du lot 3. Pour décider d’une activation par défaut, comparer les réponses justes publiées, les erreurs affirmées, les abstentions injustifiées, les passages attendus réellement admis, la couverture d’indexation et la latence. Publier les effectifs et les régressions individuelles. Un score supérieur sur des questions déjà utilisées ne qualifie pas le transfert. Le jeu C3/C5 reste un témoin de diagnostic.

## État de livraison

Les références de vérification de la première tranche sont consignées à la fin de ce document. Le lot 5 est le jalon qui permettra de juger la qualité utilisateur sur des dépôts inconnus. Le lot 6 est une extension d’origine encore à réaliser.

### Première tranche implémentée

* **Entrée et recherche.** Le scénario de publication Git vérifie un fichier `rules.unknownlang` et un `Procfile` sans extension par l’API de recherche. Le test de classement vérifie le repli BM25. Sur la révision de référence `a58e7cd6` de `astral-sh/uv`, 1 824 chemins publiés donnent le manifeste attendu. [Scénario Git](../backend/server/tests/github/git_fetch.rs) · [Référence uv](../quality/github/uv-reference.json)
* **Syntaxe.** La reconnaissance des déclarations et la promotion de candidats ont des propriétaires distincts de l’adaptateur SQLite. L’analyse Java de méthode et de délégation a également quitté le stockage. [Déclarations](../backend/server/src/domain/declarations.rs) · [Promotion](../backend/server/src/application/retrieval/declarations.rs) · [Méthodes Java](../backend/server/src/application/java_reference/method.rs)
* **Fenêtres et citations.** La projection des fenêtres de code conserve l’extrait épinglé, la plage de lignes et l’offset UTF-8 relatif. La numérotation d’une sous-fenêtre cumule son déplacement avec celui déjà appliqué. [Fenêtres](../backend/server/src/application/answers/context/code_windows.rs) · [Résolution des plages](../backend/inference/src/generation/line_citations.rs)
* **Diagnostic.** Pour le parcours de génération sur passages, l’inspection facultative expose la tentative initiale, la revue des affirmations lorsqu’elle a lieu, la réparation éventuelle et la décision de publication. Exemple headless : `ctxfab ask "…" --repository-id ID --branch main --evidence-review on --inspect-pipeline on`. Les tests d’intégration utilisent un worker contrôlé pour distinguer les scénarios. [Contrat HTTP](../contracts/openapi.yaml) · [Tests de réponses](../backend/server/tests/answers.rs)
* **Sources.** Le checkout sélectionné lit la branche ou l’événement sur l’observation GitHub Actions typée. La reconnaissance du titre Markdown a quitté SQLite. Les règles structurelles spécialisées de comparaison historique sont encore dans le parcours existant. [Observation CI](../backend/server/src/application/answers/actions.rs) · [Titres Markdown](../backend/server/src/domain/corpus/markdown.rs)

Les contrôles de cette tranche établissent l’importabilité, la recherche lexicale et la provenance des preuves dans les scénarios exercés. Une mesure comparative de réponses Qwen sur dépôts inédits reste le livrable du lot 5.
