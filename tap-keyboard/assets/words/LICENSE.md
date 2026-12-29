# License of the word lists

The word lists in this folder are data for the suggestions of tapboard, and are not under the MIT license of
the program. They are made from the data of [wordfreq](https://github.com/rspeer/wordfreq) 3.1.1 by Robyn
Speer, and are available under the [Creative Commons Attribution-ShareAlike 4.0
license](https://creativecommons.org/licenses/by-sa/4.0/), as that is.

They are changed from the original: only the most common words are left, some are taken out, and many have
capital letters again. `tools/word-lists.py` does this.

wordfreq in turn has data from

- [Google Books Ngrams](https://books.google.com/ngrams)
- [OPUS OpenSubtitles 2018](http://opus.nlpl.eu/OpenSubtitles.php), which is from
  [OpenSubtitles](http://www.opensubtitles.org/)
- the [Leeds Internet Corpus](http://corpus.leeds.ac.uk/list.html)
- [Wikipedia](https://www.wikipedia.org)
- [ParaCrawl](https://paracrawl.eu)
- SUBTLEX-US, SUBTLEX-UK, SUBTLEX-CH, SUBTLEX-DE and SUBTLEX-NL by Marc Brysbaert and others, which are
  [freely available](http://crr.ugent.be/programs-data/subtitle-frequencies)

Which words have a capital letter comes from
[spacy-lookups-data](https://github.com/explosion/spacy-lookups-data) (MIT), the first names in
[Faker](https://github.com/joke2k/faker) (MIT), and the names of places in the
[Unicode CLDR](https://cldr.unicode.org) (Unicode License v3). Words that are better not suggested are
taken out with [naughty-words](https://github.com/LDNOOBW/naughty-words-js) (CC BY 4.0).
