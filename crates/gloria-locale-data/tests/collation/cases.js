// The cases for the order of `Intl.Collator`. `cases.txt` has the result of Chrome, which `chrome.py` writes.
// `collation_cases.rs` runs this file in the engine and compares the text.
// Each list has 50 to 200 strings. A case sorts a list with a locale and options.
// Each item is separated by a vertical bar, so a list has no `|`.

const words = text => text.trim().split('|').map(s => s.replace(/^\n\s*/, ''));

const LISTS = {
  // Family names and given names. Some characters have more than one reading: 重 长 单 曾 仇 解 查 盖 区 任 尉 行 乐.
  han: words(`重庆|长沙|长大|沈阳|单雄信|曾国藩|仇英|解缙|查良镛|盖叫天|区寄|任我行|尉迟恭|行云|音乐|快乐|王伟|王芳|王秀英|李娜|李强|李敏|张伟|张敏|张静|
    刘洋|刘伟|陈静|陈杰|杨勇|杨洋|赵磊|黄磊|周杰|吴刚|徐静|孙丽|马超|朱军|胡军|郭靖|何平|林涛|高翔|罗成|郑和|梁静|谢军|宋佳|唐军|许静|韩雪|冯刚|邓超|
    曹操|彭丽|萧何|蔡琴|潘安|袁伟|于谦|董洁|余华|叶问|程昱|苏轼|魏征|吕布|丁力|沈从文|姜文|卢梭|傅雷|钟离|阿宝|阿中|中国|中文|一|二|三|十|百|千|万|亿|
    龍|龙|龜|龟|臺灣|台湾|國|国|語|语|藏文|西藏|𠮷野家|㐀|﨎|豈|銀行|银行|b|a|ä|中|阿|Z|9|10|（注）|、|。|你好|您好|朝阳|调查|调整|还是|归还`),
  kana: words(`あ|ア|ぁ|ァ|ｱ|か|が|カ|ガ|ヵ|き|ぎ|きゃ|きや|キャ|キヤ|は|ば|ぱ|ハ|バ|パ|はは|はば|ばば|ハハ|カー|カア|カイ|かあ|サーカス|さあかす|サアカス|すず|すゝ|すゞ|
    スヽ|スヾ|ん|ン|を|ヲ|ゔ|ヴ|っ|つ|ッ|ツ|データ|テータ|でえた|りんご|リンゴ|ﾘﾝｺﾞ|東京|京都|大阪|日本|日本語|亜|唖|娃|阿|哀|愛|挨|姶|逢|葵|茜|穐|悪|握|渥|山田|山本|
    佐藤|鈴木|高橋|髙橋|斎藤|齋藤|斉藤|渡辺|渡邊|渡邉|㌔|㍻|ー|・|「か」|か゛|か\u3099|コード|コート|コオド|Windows|Ｗｉｎ|ａ|Ａ|a|A|１|1|①|2|一|二|三`),
  hangul: words(`가|각|간|갇|갈|감|강|가나|가다|나|낙|다|라|마|바|사|아|자|차|카|타|파|하|힣|까|깍|따|빠|싸|짜|ㄱ|ㄲ|ㄴ|ㅏ|ㅑ|\u1100\u1161|\u1100\u1161\u11a8|김철수|김영희|이민호|이영희|박지성|
    최민식|정우성|한글|한국|한국어|서울|부산|대구|인천|광주|大韓民國|韓國|金|李|朴|崔|鄭|加|佳|假|價|家|街|角|各|刻|國|北|伽|㉠|㈀|㉮|１|1|a|B|가 나|가-나|안녕하세요|안녕히|안내|읽다|읽기|잃다`),
  thai: words(`กก|กข|กา|กำ|กิ|กี|กุ|เก|แก|โก|ใก|ไก|เกม|เกาะ|แกง|ขา|เข|เขา|ไข่|ไข|ไข้|ไข๊|ค|คน|งู|จาน|ฉัน|ช้าง|ซอ|ญาติ|ฎ|ฐาน|ณ|เด็ก|ดี|ตา|ถุง|ทาง|ธง|นา|น้ำ|น้า|บ้าน|ปลา|ผี|ฝน|พ่อ|ฟ้า|ภาษา|แม่|
    แม|มา|ยา|รถ|ฤดู|เรา|ลม|ฦ|วัน|ศาล|ษ|เสือ|เสีย|หมา|หมู|ฬ|อา|ฮา|ๆ|ฯ|ก็|กว่า|เงิน|เ|แ|๑|๒|๑๐|1|กรุงเทพ|กรุงเทพฯ|กรุง-เทพ|a|ແກ|ເກ|ກາ|ไทย`),
  cyrillic: words(`а|А|б|в|г|ґ|Ґ|д|ђ|ѓ|е|ё|Ё|є|ж|з|и|і|ї|й|ј|к|ќ|л|љ|м|н|њ|о|п|р|с|т|ћ|у|ў|ф|х|ц|ч|џ|ш|щ|ъ|ы|ь|э|ю|я|ёж|еж|ежа|елка|ёлка|елка2|мир|МИР|Мир|мыр|Москва|Санкт-Петербург|
    Санкт Петербург|санки|Санкт|объём|объем|подъезд|Київ|Киев|Їжак|гора|ґанок|ғ|қ|ң|ө|ү|ұ|һ|ә|a|Я|№ 5|№ 10|«мир»`),
  // The letters and the letter pairs that the languages with Latin letters change.
  latin: words(`a|A|á|Á|à|â|ã|ä|Ä|ae|Ae|AE|æ|Æ|å|Å|aa|Aa|AA|aß|ass|az|ą|ab|b|c|C|ç|ć|č|Č|cs|ccs|ch|Ch|CH|cz|d|đ|Đ|ð|dz|dž|Dž|DŽ|ǆ|ddz|dzs|e|é|è|ê|ë|ę|ė|ě|ə|f|g|ğ|ģ|gb|gy|h|ħ|i|İ|ı|I|í|î|ï|į|
    j|k|ķ|l|lj|ll|Ll|LL|ł|Ł|ļ|ľ|ly|m|n|ñ|Ñ|ń|ň|ng|nj|ny|o|ó|ò|ô|ö|Ö|oe|œ|ø|Ø|ő|õ|ơ|ọ|p|q|r|ř|rr|s|ś|š|Š|ş|ș|sh|ß|ẞ|ss|sz|t|ţ|ț|ť|th|þ|Þ|u|ú|ù|ü|Ü|ue|ű|ư|ū|v|w|x|y|ý|ÿ|ỳ|z|ź|ż|ž|Ž|zh|zs`),
  words: words(`cote|coté|côte|côté|COTE|Côté|résumé|Resume|resume|Résumé|Straße|Strasse|STRASSE|Straßen|Müller|Mueller|Muller|MÜLLER|Mahler|Göbel|Goebel|Gobel|Goethe|Götz|Ärger|Arger|Apfel|Äpfel|
    Öl|Ol|Ofen|Über|Uber|Zebra|zebra|Ångström|Angstrom|Aarhus|Århus|Ærø|Øst|Ost|Zürich|Zurich|år|ar|øl|ol|ñandú|nandú|nunca|año|ano|llama|lima|luz|chico|cima|cuna|curva|Čapek|Capek|Cerny|Černý|chata|
    cibule|Hudec|chleba|ihned|řeka|reka|rok|Šimek|Simek|žába|zaba|Łódź|Lodz|Żaba|coop|co-op|CO-OP|co op|coöp|cooperate|naïve|naive|œuvre|oeuvre|élève|eleve|élevé|Vv|Ww|wagen|vagn|Vagn|Wagen|vit|İstanbul|ısı|isi`),
  // Digits, punctuation, symbols, and emoji.
  mixed: words(`1|2|10|02|002|1.5|1,5|1.10|1.9|100|99|item 1|item 2|item 10|item 02|item-2|item_2|item2|Item 2|a1b2|a1b10|a01b2|٣|١٢|३|１２|½|²|2²|③|㊿|Ⅳ|iv|file.txt|file-1.txt|file1.txt|file 1.txt|file_1.txt|File1.txt|
    file10.txt|file9.txt|v1.10.0|v1.9.0| a|a |a b|ab|a-b|a–b|a—b|a_b|a.b|a,b|a;b|a:b|a!b|a?b|a'b|a’b|a"b|a“b|(ab)|[ab]|{ab}|a@b|a*b|a/b|a&b|a#b|a%b|a+b|a<b|a=b|a>b|a$b|a€b|a£b|a¥b|a^b|a~b|a©b|a\u00a0b|
    a\u00adb|a\u200db|😀|😂|👍|👍🏽|🏽|❤|❤\ufe0f|👩\u200d❤\ufe0f\u200d👩|🇨🇳|🇩🇪|🎉|☀|☀\ufe0f|→|∞|≠|√|™|\u0301|a\u0301|á|a\u0323\u0301|a\u0301\u0323|\ud800|\ufffd|\uffff|\ufffe|\u0000|\u0009|\u000a|`),
};

// One option at a time, and the pairs that have an effect on each other.
const OPTIONS = [
  { sensitivity: 'base' }, { sensitivity: 'accent' }, { sensitivity: 'case' }, { ignorePunctuation: true }, { ignorePunctuation: false },
  { numeric: true }, { caseFirst: 'upper' }, { caseFirst: 'lower' }, { caseFirst: 'false' }, { usage: 'search' },
  { caseFirst: 'upper', sensitivity: 'case' }, { usage: 'search', sensitivity: 'base' }, { numeric: true, ignorePunctuation: true, sensitivity: 'base' },
];

// The locales of each list. The locales of `options` run with each option, the others only with the default.
const CASES = [
  { list: 'han', options: 'zh zh-Hant', plain: 'zh-u-co-stroke zh-u-co-zhuyin zh-Hant-u-co-pinyin zh-TW zh-HK ja ja-u-co-unihan ko ko-u-co-unihan en' },
  { list: 'kana', options: 'ja', plain: 'en zh' },
  { list: 'hangul', options: 'ko', plain: 'en ko-u-co-searchjl ja' },
  { list: 'thai', options: 'th', plain: 'en' },
  { list: 'cyrillic', options: 'ru uk', plain: 'en bg sr sr-Latn' },
  { list: 'latin', options: 'de sv da', plain: 'en de-u-co-phonebk de-AT-u-co-phonebk es es-u-co-trad cs sk pl hu hr sl et lt lv ro tr vi vi-u-co-trad nb no fi fi-u-co-trad sv-u-co-trad ca fil fr fr-CA en-u-co-eor' },
  { list: 'words', options: 'de fr fr-CA cs es', plain: 'en sv da nb fi de-u-co-phonebk es-u-co-trad pl tr hu' },
  { list: 'mixed', options: 'en zh', plain: 'th ar da en-u-co-emoji de ja' },
];

const show = s => JSON.stringify(s).slice(1, -1).replace(/[\u007F-\u00a0\u00ad\u200b-\u200f\u2028-\u202e\ufe0f\ufffe\uffff]/g, c => '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0'));

// The sorted list. ` = ` is between two equal strings, and ` | ` is between two strings that are not equal.
function sorted(list, collator) {
  const items = list.slice().sort(collator.compare);
  return items.map((s, i) => (i === 0 ? '' : collator.compare(items[i - 1], s) === 0 ? ' = ' : ' | ') + show(s)).join('');
}

function run() {
  const lines = [];
  for (const { list, options, plain } of CASES) {
    const one = (locale, option) => {
      const collator = new Intl.Collator(locale, option);
      const { ignorePunctuation, caseFirst } = collator.resolvedOptions();
      lines.push(`## ${list} ${locale} ${JSON.stringify(option)} -> ${ignorePunctuation} ${caseFirst}`, sorted(LISTS[list], collator));
    };
    for (const locale of options.split(' ')) for (const option of [{}, ...OPTIONS]) one(locale, option);
    for (const locale of plain.split(' ')) one(locale, {});
  }
  return lines.join('\n') + '\n';
}
