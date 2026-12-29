#!/usr/bin/env python3
"""Makes the word lists of the on-screen keyboard, tap-keyboard/assets/words/*.txt.

They are in the source already, so this is only for making them anew. It needs msgpack, and
these packages, unpacked into one folder each:

    pip download --no-deps wordfreq==3.1.1 spacy-lookups-data==1.0.5 faker
    npm pack naughty-words@1.2.0 cldr-localenames-full cldr-dates-full

    word-lists.py WORDFREQ SPACY FAKER NAUGHTY LOCALENAMES DATES

Each list has the most common words of a language, the most common ones first. The order is
that of wordfreq, which has all words in small letters. The other packages say which of them
have capital ones, and which are better not suggested.
"""

import gzip
import importlib.util
import json
import pathlib
import sys

import msgpack

OUT = pathlib.Path(__file__).parent.parent / "tap-keyboard/assets/words"
COUNT = 20000
LONGEST = 24
# Our name for the language, and what the packages call it
LANGUAGES = {
    "cs": ("cs_CZ", "cs"),
    "da": ("da_DK", "da"),
    "de": ("de_DE", "de"),
    "el": ("el_GR", "el"),
    "en": ("en_US", "en"),
    "es": ("es_ES", "es"),
    "fi": ("fi_FI", "fi"),
    "fr": ("fr_FR", "fr"),
    "it": ("it_IT", "it"),
    "nb": ("no_NO", "no"),
    "nl": ("nl_NL", "nl"),
    "pl": ("pl_PL", "pl"),
    "pt": ("pt_PT", "pt"),
    "ru": ("ru_RU", "ru"),
    "sv": ("sv_SE", "sv"),
    "uk": ("uk_UA", "uk"),
}
ALPHABETS = {
    "ru": "абвгдеёжзийклмнопрстуфхцчшщъыьэюя",
    "uk": "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя",
    "el": "αβγδεζηθικλμνξοπρσςτυφχψωάέήίόύώϊϋΐΰ",
    "cs": "aábcčdďeéěfghiíjklmnňoópqrřsštťuúůvwxyýzž",
    "da": "abcdefghijklmnopqrstuvwxyzæøåé",
    "de": "abcdefghijklmnopqrstuvwxyzäöüßé",
    "en": "abcdefghijklmnopqrstuvwxyzéèêëïñçöü",
    "es": "abcdefghijklmnñopqrstuvwxyzáéíóúü",
    "fi": "abcdefghijklmnopqrstuvwxyzåäöšž",
    "fr": "abcdefghijklmnopqrstuvwxyzàâæçéèêëîïôœùûüÿ",
    "it": "abcdefghijklmnopqrstuvwxyzàèéìíòóùú",
    "nb": "abcdefghijklmnopqrstuvwxyzæøåéèêòóô",
    "nl": "abcdefghijklmnopqrstuvwxyzéèëêïíöóüúáä",
    "pl": "aąbcćdeęfghijklłmnńoópqrsśtuvwxyzźż",
    "pt": "abcdefghijklmnopqrstuvwxyzáâãàçéêíóôõú",
    "sv": "abcdefghijklmnopqrstuvwxyzåäöé",
}
# wordfreq has the parts before and after the apostrophe on their own, except in English.
ELISIONS = {"fr": ["l", "d", "j", "qu", "c", "n", "s", "m", "t"], "it": ["l", "d", "un", "dell", "all"]}
ENGLISH_CAPITALS = {"i": "I", "i'm": "I'm", "i'll": "I'll", "i've": "I've", "i'd": "I'd"}
# Names of people that are other words more often
SMALL = {
    "en": "will mark may bill grant hope faith grace rose jack march hi hey hello oh ah wow".split(),
}
# Written without the apostrophe that they need
MISTAKES = {"en": "dont cant wont didnt doesnt isnt wasnt arent couldnt wouldnt shouldnt havent hasnt im ive "
            "youre youve theyre thats whats lets".split()}

# For the languages that have numbers on this. At the start of a sentence every word has a capital
# letter, so it takes more than being written like that more often. Less in German, where many nouns are verbs as well.
MARGIN = {"de": 0.7, "en": 0.75, "es": 1.5}
ENDINGS = ["", "s", "es", "ed", "d", "er", "ers", "ing"]
UNWANTED_ANYWHERE = ["nigga", "nigger"]


def read_gz(path):
    with gzip.open(path) as file:
        return json.load(file)


def frequency_order(folder, language):
    """The words of a language, the most common ones first."""
    data = folder / "wordfreq/data"
    path = data / f"large_{language}.msgpack.gz"
    if not path.exists():
        path = data / f"small_{language}.msgpack.gz"
    with gzip.open(path) as file:
        # The first entry describes the file. The others are groups of equally common words.
        for group in msgpack.load(file, raw=False)[1:]:
            yield from group


def cased_words(folder, language):
    """How likely words are as they are written, for the languages that have this."""
    path = folder / f"spacy_lookups_data/data/{language}_lexeme_prob.json.gz"
    return read_gz(path) if language in MARGIN else {}


def small_words(folder, language):
    """Words that exist in small letters."""
    found = set()
    for path in (folder / "spacy_lookups_data/data").glob(f"{language}_lemma_lookup*.json.gz"):
        for key, value in read_gz(path).items():
            values = value if isinstance(value, list) else [value]
            found.update(word for word in [key, *values] if word == word.lower())
    return found


def first_names(folder, locale):
    path = folder / f"faker/providers/person/{locale}/__init__.py"
    sys.path.insert(0, str(folder))
    spec = importlib.util.spec_from_file_location("names", path, submodule_search_locations=[])
    module = importlib.util.module_from_spec(spec)
    module.__package__ = f"faker.providers.person.{locale}"
    spec.loader.exec_module(module)
    provider = module.Provider
    lists = [getattr(provider, name) for name in dir(provider) if name.startswith("first_names")]
    return {name for names in lists for name in names}


def places(names, dates, locale):
    """Countries and big cities."""
    main = json.loads((names / f"package/main/{locale}/territories.json").read_text())
    found = set(main["main"][locale]["localeDisplayNames"]["territories"].values())
    main = json.loads((dates / f"package/main/{locale}/timeZoneNames.json").read_text())

    def cities(node):
        if "exemplarCity" in node:
            found.add(node["exemplarCity"])
        for value in node.values():
            if isinstance(value, dict):
                cities(value)

    cities(main["main"][locale]["dates"]["timeZoneNames"]["zone"])
    return found


def capital(word):
    return word[0].upper() + word[1:]


def make(language, wordfreq, spacy, faker, naughty, names, dates):
    locale, naughty_name = LANGUAGES[language]
    path = naughty / f"package/{naughty_name}.json"
    unwanted = json.loads(path.read_text()) if path.exists() else []
    unwanted = {word.lower() + ending for word in unwanted + UNWANTED_ANYWHERE for ending in ENDINGS}
    cased = cased_words(spacy, language)
    small = small_words(spacy, language) | set(SMALL.get(language, []))
    proper = {}
    known_names = places(names, dates, "no" if language == "nb" else language)
    if small:
        # Without that, nothing would tell names from words such as "love" and "life" in Greek.
        known_names |= first_names(faker, locale)
    for name in known_names:
        if name[:1].isupper() and " " not in name and name.lower() not in small:
            proper[name.lower()] = name
    alphabet = set(ALPHABETS[language]) | {"'"}

    def written(word):
        if language == "en" and word in ENGLISH_CAPITALS:
            return ENGLISH_CAPITALS[word]
        if "'" in word:
            return word
        if word in cased or capital(word) in cased:
            is_name = cased.get(capital(word), -30) > cased.get(word, -30) + MARGIN[language]
            return capital(word) if is_name and word not in SMALL.get(language, []) else word
        return proper.get(word, word)

    parts = ELISIONS.get(language, [])
    result = []
    for word in frequency_order(wordfreq, language):
        word = word.replace("’", "'")
        if language == "el" and word.endswith("σ"):
            # wordfreq does not tell the two forms of this letter apart.
            word = word[:-1] + "ς"
        if len(word) > LONGEST or not set(word) <= alphabet or word in unwanted:
            continue
        if len(word) < 2 and word != "i" or word[0] == "'" or word[-1] == "'":
            continue
        if word in parts or word in MISTAKES.get(language, []):
            continue
        result.append(written(word))
        if len(result) == COUNT:
            break
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{language}.txt").write_text("\n".join(result) + "\n")
    capitals = sum(word != word.lower() for word in result)
    print(language, len(result), "words,", capitals, "with a capital letter")


folders = [pathlib.Path(folder) for folder in sys.argv[1:]]
if len(folders) != 6:
    sys.exit(__doc__)
for language in LANGUAGES:
    make(language, *folders)
