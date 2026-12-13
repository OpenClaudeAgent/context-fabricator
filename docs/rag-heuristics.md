# Audit historique des heuristiques du RAG

Cet inventaire décrit le code du 28 novembre. Plusieurs modules et règles ont depuis été supprimés. Les noms et numéros de ligne sont des repères historiques. Voir [le parcours actuel](../ARCHITECTURE.md#repository-question-answering).

Audit statique du parcours Rust de question-réponse sur dépôt, le 28 novembre 2026. Le catalogue contient **73 décisions fonctionnelles**. Classes exclusives : **27 G**, indépendantes du langage de programmation et du dépôt ; **27 L**, dépendantes de la grammaire ou des conventions d’un langage ; **19 D**, dépendantes d’un format, fournisseur, domaine ou idiome ; **0 R** dont le déclencheur exige l’identité d’un dépôt dans le parcours inspecté. Une règle générique peut dépendre de la langue naturelle. Une règle D ou L peut surapprendre un benchmark sans citer son dépôt.

L’unité est une décision observable avec une entrée et un effet propres. Un déclencheur, son extraction et le prompt qui applique la même décision forment une seule entrée. Plusieurs choix indépendants dans un même module ont plusieurs entrées. Les adaptateurs d’une même capacité sont regroupés. Chaque repère désigne un emplacement représentatif dans la version auditée. Le classement retient la dépendance la plus spécifique, identité puis langage puis convention puis générique.

Périmètre : sélection de passages, recherche, graphe, preuves de comparaison Git et de CI, assemblage, production et récupération de citations. Les algorithmes de base BM25 et similarité vectorielle, les limites techniques, la synchronisation, le téléchargement des modèles, les jeux de benchmark, la télémétrie et l’ouverture exacte des octets à une révision sont hors du compte. Les choix qui orientent ces primitives sont inclus. La normalisation JavaScript/Python dans une preuve est comptée par comportement, indépendamment des fonctions auxiliaires. Un seuil numérique ou une variante de vocabulaire n’ajoute pas une ligne. Ce décompte manuel est reproductible à cette granularité ; il ne mesure ni la fréquence d’activation ni l’efficacité.

## Corpus et recherche (15)

| ID | Classe | Décision | Source |
|---|---|---|---|
| 01 | G | Découper le texte en passages bornés en choisissant la frontière. | passage, L46 |
| 02 | G | Distinguer prose contextualisée et requête à littéral source pour autoriser reformulation et pondération. | mod, L240 |
| 03 | G | Extraire et résoudre un fichier mentionné avant la recherche libre. | search_references, L137 |
| 04 | G | Extraire les identifiants de la question pour privilégier les occurrences ciblées. | search_references, L165 |
| 05 | L | Promouvoir une définition par extension, modificateurs et mots-clés ; reconnaissance dans le domaine, sélection dans la recherche. | déclarations · sélection |
| 06 | L | Interpréter une mention de classe, membre ou fichier Java. | java_reference, L18 |
| 07 | L | Choisir une méthode Java par classe, visibilité, signature ou surcharge non ambiguë. | méthodes Java |
| 08 | L | Suivre le retour délégué vers une implémentation Java locale identifiable. | délégation Java |
| 09 | G | Fusionner les rangs lexical et dense selon la prose et préserver un premier candidat lexical. | ranking, L36 |
| 10 | G | Déclencher une reformulation pour la prose détectée dans une langue autre que l’anglais. | answers, L311 |
| 11 | G | Revenir à la recherche lexicale lorsque le parcours hybride est indisponible dans les conditions admises. | passage_retrieval, L230 |
| 12 | G | Entrelacer les résultats de la requête originale et de sa reformulation. | context, L299 |
| 13 | G | Admettre ou repousser les fixtures selon la demande de tests et le chemin. | context, L366 |
| 14 | D | Déterminer si le README est la source demandée, avec exclusions pour les comparaisons et indice de dépôt. | search_references, L21 |
| 15 | D | Choisir la section documentaire par son titre. | titres Markdown |

## Assemblage du contexte (19)

| ID | Classe | Décision | Source |
|---|---|---|---|
| 16 | G | Écarter un passage redondant par chevauchement. | context, L260 |
| 17 | G | Limiter la domination d’un fichier et différer les passages supplémentaires selon le parcours. | context, L67 |
| 18 | G | Compléter des ancres par les passages qui les suivent. | context, L100 |
| 19 | D | Reconnaître une implémentation d’après extension et conventions de fichier. | context, L204 |
| 20 | G | Détecter une demande causale contrastive par le vocabulaire français ou anglais. | context, L192 |
| 21 | G | Pondérer des termes distinctifs de la question par leur rareté parmi les candidats. | lexical_anchors, L10 |
| 22 | G | Choisir une fenêtre contiguë sur les correspondances lexicales et conserver le voisinage. | focus, L9 |
| 23 | D | Relier des extraits par une expression indexée commune, sous hypothèse de syntaxe à crochets. | lexical_anchors, L45 |
| 24 | D | Repérer la comparaison de codes HTTP et favoriser les passages couvrant les statuts. | context, L168 |
| 25 | L | Isoler une condition de redirection à partir de la forme « if … status_code ». | citation_options, L83 |
| 26 | L | Sélectionner une déclaration Python non ambiguë, son corps et les fenêtres complémentaires. | python_definition, L84 |
| 27 | L | Chercher le retour d’une fonction libre Rust selon la formulation de la question. | code_windows, L32 |
| 28 | D | Chercher dans un guide les options de recherche pour fichiers cachés et exclusions. | code_windows, L64 |
| 29 | L | Associer valeur et constante de la question au rejet direct dans une garde JS/TS. | validation_guard, L10 |
| 30 | L | Pour une option abrégée Java, chercher le défaut de matching et la branche ambiguë. | java_focus, L37 |
| 31 | L | Pour une suppression Java, rapprocher setter, suppression et test du cas null. | java_focus, L22 |
| 32 | L | Pour une valeur littérale Java, rapprocher méthode publique et helper privé. | java_focus, L29 |
| 33 | G | Entrelacer les familles code, changement et exécution. | mixed, L52 |
| 34 | G | Essayer un préfixe du classement puis compacter selon la taille en préservant le premier passage. | packing, L70 |

## Relations, historique et CI (24)

| ID | Classe | Décision | Source |
|---|---|---|---|
| 35 | L | Estimer quelles déclarations et références Rust sont exploitables en présence d’attributs. | parse, L51 |
| 36 | L | Résoudre les références Rust selon visibilité, chemin et portée. | resolve, L39 |
| 37 | L | Interpréter une demande sur un appel Rust et sélectionner l’arête avec ses arguments ou son appelant. | graph_context, L231 |
| 38 | D | Reconnaître une demande sur les appelants applicatifs et signaler la couverture manquante. | graph_context, L196 |
| 39 | L | Associer une déclaration Rust à un usage effectif via module et import local. | linked, L88 |
| 40 | L | Déduire la dimension d’une constante Rust d’après son nom et normaliser la quantité citée. | quantities, L99 |
| 41 | G | Classer la recherche lexicale des hunks de la lignée publiée avec pondération propre aux champs historiques. | history_search, L136 |
| 42 | G | Localiser les changements en hunks bornés avec contexte adjacent. | hunks, L187 |
| 43 | G | Classer les hunks par termes distinctifs dans la comparaison et traiter le candidat unique. | candidates, L175 |
| 44 | L | Vérifier qu’un symbole ajouté est une déclaration et sélectionner ses lignes exécutables via la syntaxe supportée. | declarations, L131 |
| 45 | D | Identifier une entrée ajoutée unique dans un changelog. | additions, L68 |
| 46 | L | Déterminer si l’expression retournée et les appels changent entre deux corps de fonction. | changed_calls, L141 |
| 47 | L | Distinguer écriture sur une copie et mutation de l’argument selon la forme de l’objet. | object_effects, L8 |
| 48 | L | Rattacher le contrat de panique documenté à la déclaration Rust ajoutée. | declarations, L198 |
| 49 | L | Reconnaître l’extraction Rust vers un helper cold et le transfert du receveur. | extraction, L4 |
| 50 | L | Reconnaître le déplacement d’une méthode Rust vers une implémentation de trait. | structural, L155 |
| 51 | D | Relier une version Cargo à la mise à jour de l’URL racine docs.rs. | structural, L193 |
| 52 | L | Ajouter les commentaires ou diagnostics modifiés reconnus par leur syntaxe et leur recouvrement lexical avec la réponse. | structural, L245 |
| 53 | G | Choisir un témoin inchangé du côté approprié pour une assertion de comparaison. | verification, L29 |
| 54 | D | Reconnaître une demande d’observation CI et identifier dépôt, run et tentative. | actions_scope, L244 |
| 55 | D | Distinguer une question sur un job ou une étape de la conclusion globale. | actions_capability, L7 |
| 56 | D | Reconnaître les formulations de dernière exécution et sélectionner le dernier run pertinent. | latest_workflow, L17 |
| 57 | D | Associer la question de checkout sélectionné au champ observé et à la preuve source. | checkout, L14 |
| 58 | D | Rattacher des affirmations sur les options au test de préfixe ou aux flags réellement visibles. | checkout, L223 |

## Génération, revue et citations (15)

| ID | Classe | Décision | Source |
|---|---|---|---|
| 59 | G | Choisir la langue de réponse d’après préférence et détection. | answers, L610 |
| 60 | D | Repérer garde, prédicat et retour inchangé à démontrer. | causal_evidence, L159 |
| 61 | D | Identifier une chaîne de transformations par la forme des lignes et en demander le déroulé. | causal_evidence, L132 |
| 62 | G | Faire juger la couverture de la réponse à partir des seules lignes citées. | causal_evidence, L67 |
| 63 | G | Accepter un extrait littéral proposé comme réponse directe après revue. | causal_evidence, L98 |
| 64 | D | Étendre une plage aux affectations voisines qui alimentent son expression. | finding_review, L20 |
| 65 | G | Retenter un brouillon avec des instructions de réparation dans le budget restant. | answers, L536 |
| 66 | G | Récupérer une citation attribuée au mauvais passage seulement sur correspondance non ambiguë dans le fichier épinglé. | code_quotes, L27 |
| 67 | G | Réconcilier les retours à la ligne d’une citation avec le texte source. | code_quotes, L246 |
| 68 | L | Étendre une citation de throw à sa garde directe. | code_quotes, L353 |
| 69 | L | Rouvrir un paragraphe de documentation Rust replié. | code_quotes, L164 |
| 70 | L | Rétablir une citation dans le paragraphe Javadoc d’origine. | java_doc_quotes, L12 |
| 71 | L | Réconcilier l’espacement des wildcards de types Java. | java_doc_quotes, L103 |
| 72 | D | Retrouver en Markdown la ligne dont les délimiteurs ont été rendus. | markdown_quotes, L11 |
| 73 | D | Relocaliser une citation de prose ou de README uniquement sur une disposition unique compatible. | markdown_quotes, L173 |


## Architecture cible et ordre de migration

La [roadmap multi-dépôt](rag-roadmap.md) suit les extractions livrées, les scénarios de vérification et le transfert restant à qualifier.

**1. Rendre observable la frontière entre génération, revue et publication.** Garder séparément le brouillon initial, les plages soumises, le verdict par affirmation, la tentative de réparation et le résultat final. La réouverture d’une plage est déterministe ; le jugement selon lequel cette plage démontre une affirmation reste faillible. Sur C3 et C5, six éléments sur six atteignent désormais le prompt, puis le brouillon enregistré est vide. Les traces actuelles ne permettent pas d’attribuer cet échec à Qwen ou à la revue. Vérifier cette distinction avec un témoin qui répond juste, un qui s’abstient d’emblée et un dont la citation est rejetée.

**2. Donner un seul propriétaire à la sélection des preuves.** Le moteur d’assemblage reçoit des candidats avec identité immuable, plage, rang et origine. Il choisit les plages complémentaires, les fait tenir dans le budget et conserve la raison de chaque exclusion jusqu’au prompt effectivement envoyé. Introduire ce contrat autour de la sélection actuelle, puis faire lire les mêmes plages à la génération et à la validation. Vérifier sur C3 la branche et le formatage, sur C5 la règle et le consommateur, ainsi que le comportement de repli sur un format inconnu.

**3. Déplacer les décisions de syntaxe derrière des capacités.** Commencer par la promotion des déclarations dans SQLite et la résolution de méthode Java. Une stratégie de langage reçoit le texte épinglé et répond avec des faits localisés, par exemple déclaration, appel résolu, garde ou retour. Elle peut aussi déclarer que l’analyse est indisponible ou ambiguë. SQLite persiste et interroge ces faits ; le moteur de contexte décide lesquels utiliser. Enregistrer les stratégies dans la composition existante. Garder le parcours lexical disponible pour les fichiers sans analyseur. Une question Python, Java ou TypeScript devrait demander la même capacité pour distinguer déclaration et simple appel.

**4. Isoler les conventions par type de source.** Le lecteur Git fournit les deux côtés d’un changement ; le lecteur GitHub Actions fournit les observations de run, job ou étape ; un lecteur Markdown expose sections et paragraphes. Le cœur décide si ces faits suffisent à la question. Traiter en premier les recettes les plus étroites : préfixes d’options Java, association hidden/ignore, extraction Rust marquée cold, synchronisation Cargo/docs.rs. Conserver chacune comme comportement de référence jusqu’à comparaison avec une capacité plus large.

**Migration et décision de livraison.** Extraire une capacité à la fois, en maintenant la route publique existante. Pour une extraction mécanique, comparer à preuve identique les candidats, les plages envoyées, les citations et les abstentions. Pour un changement de politique, geler des questions inédites avec la capacité requise et les faits attendus, puis comparer les deux parcours en headless à modèle identique. Publier exactitude, erreurs acceptées, abstentions injustifiées, couverture des preuves et latence. Les suites connues servent à détecter les régressions. Le test de transfert doit montrer que la nouvelle capacité a effectivement été activée.

Le catalogue reste une documentation des décisions. Le moteur n’a pas besoin de 73 classes ni d’un routeur central qui connaît chaque question. Les stratégies conviennent aux différences réelles de grammaire ou de fournisseur. Un ordre de classement ou une règle de budget reste une politique du moteur commun.
