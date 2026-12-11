// Sentences to read aloud while recording a voice clone, per spoken language. They mix everyday
// meeting phrases, questions, numbers and different vowel/consonant sounds so the clone captures
// the way you really talk. Roughly 6-10 seconds each when read at a natural pace.

export const CONSENT_TEXT: Record<string, string> = {
  'zh-TW': '我同意使用我的聲音建立 AI 語音。這是我自己的聲音，只用於我自己的會議翻譯。',
  'zh-CN': '我同意使用我的声音创建 AI 语音。这是我自己的声音，只用于我自己的会议翻译。',
  en: 'I agree to create an AI voice from my own voice. This is my own voice, and I will only use it for my own meeting translation.',
  ja: '私は自分の声を使って AI 音声を作成することに同意します。これは私自身の声であり、自分の会議の翻訳にのみ使用します。',
  ko: '저는 제 목소리로 AI 음성을 만드는 것에 동의합니다. 이것은 제 목소리이며, 제 회의 번역에만 사용하겠습니다.',
  es: 'Acepto crear una voz de IA a partir de mi propia voz. Esta es mi voz y solo la usaré para la traducción de mis propias reuniones.',
};

export const SCRIPTS: Record<string, string[]> = {
  'zh-TW': [
    '大家早安，謝謝各位今天抽空參加這場會議，我們先花幾分鐘確認一下今天的議程。',
    '上一季的營收成長了百分之十二點五，比原本的預期高出不少，這主要是因為新產品提早上線。',
    '請問這個功能什麼時候可以交付？如果時程有風險，我們是不是應該先跟客戶溝通？',
    '我的看法是，與其一次做完所有需求，不如先做最重要的三項，再根據使用者的回饋慢慢調整。',
    '太好了！這個結果真的讓我很驚喜，辛苦團隊每一位夥伴了。',
    '不好意思，我剛剛沒有聽清楚，可以請你再說一次嗎？我想確認一下預算是兩百八十萬還是三百八十萬。',
    '下週三下午兩點半，我們在三樓的會議室碰面，如果臨時有狀況，請提前在群組裡通知大家。',
    '雖然這個方案成本比較高，但是長期來看，它可以節省不少維護的時間，也比較容易擴充。',
    '首先，我們要釐清問題的根本原因；接著，討論幾個可行的解法；最後，決定由誰負責、什麼時候完成。',
    '昨天晚上我看了一下數據，發現週末的流量突然增加，可能跟社群上的那則貼文有關係。',
    '我完全同意你的意見，不過在正式上線之前，我們還需要再做一輪測試，確保系統穩定。',
    '好的，那我來整理今天的會議記錄，並且在明天中午以前寄給大家，有任何問題隨時告訴我。',
    '真的非常感謝大家的時間與討論，我們下次會議再見，祝大家有個愉快的一天。',
  ],
  'zh-CN': [
    '大家早上好，谢谢各位今天抽空参加这场会议，我们先花几分钟确认一下今天的议程。',
    '上一季度的营收增长了百分之十二点五，比原本的预期高出不少，这主要是因为新产品提前上线。',
    '请问这个功能什么时候可以交付？如果进度有风险，我们是不是应该先跟客户沟通？',
    '我的看法是，与其一次做完所有需求，不如先做最重要的三项，再根据用户的反馈慢慢调整。',
    '太好了！这个结果真的让我很惊喜，辛苦团队每一位伙伴了。',
    '不好意思，我刚才没有听清楚，可以请你再说一遍吗？我想确认一下预算是两百八十万还是三百八十万。',
    '下周三下午两点半，我们在三楼的会议室碰面，如果临时有情况，请提前在群里通知大家。',
    '虽然这个方案成本比较高，但是从长期来看，它可以节省不少维护的时间，也比较容易扩展。',
    '首先，我们要弄清楚问题的根本原因；接着，讨论几个可行的解决办法；最后，决定由谁负责、什么时候完成。',
    '昨天晚上我看了一下数据，发现周末的流量突然增加，可能跟社交媒体上的那条帖子有关系。',
    '我完全同意你的意见，不过在正式上线之前，我们还需要再做一轮测试，确保系统稳定。',
    '好的，那我来整理今天的会议记录，并且在明天中午以前发给大家，有任何问题随时告诉我。',
    '真的非常感谢大家的时间与讨论，我们下次会议再见，祝大家有个愉快的一天。',
  ],
  en: [
    'Good morning, everyone. Thanks for making the time today; let me quickly walk through the agenda.',
    'Revenue grew twelve and a half percent last quarter, which is well above what we expected, mostly because the new product launched early.',
    'When can we realistically deliver this feature? And if the schedule is at risk, shouldn\'t we talk to the customer first?',
    'My view is that instead of building everything at once, we should ship the three most important pieces and adjust based on feedback.',
    'That\'s great news! Honestly, I\'m really pleased with this result. Thank you, team.',
    'Sorry, I didn\'t quite catch that. Could you say it again? I want to be sure whether the budget is two hundred eighty thousand or three hundred eighty thousand.',
    'Let\'s meet next Wednesday at two thirty in the third-floor conference room, and if anything changes, please post it in the group chat.',
    'Although this option costs more up front, it should save us a lot of maintenance time and be much easier to extend over the years.',
    'First, we need to understand the root cause; second, we discuss a few workable solutions; and finally, we decide who owns it and when it\'s due.',
    'I looked at the numbers last night and noticed traffic jumped over the weekend, probably because of that post on social media.',
    'I completely agree with you, but before we go live we should run one more round of testing to make sure everything is stable.',
    'Okay, I\'ll write up the notes from today and send them out before noon tomorrow. Please let me know if I missed anything.',
    'Thank you all so much for your time and your input. See you at the next meeting, and have a wonderful day.',
  ],
  ja: [
    'みなさん、おはようございます。本日はお忙しい中お集まりいただき、ありがとうございます。まず簡単にアジェンダを確認します。',
    '前四半期の売上は十二・五パーセント増加し、予想を大きく上回りました。主な理由は、新製品を前倒しで発売できたことです。',
    'この機能はいつ納品できますか。もしスケジュールにリスクがあるなら、先にお客様へ連絡したほうがよいのではないでしょうか。',
    '私の考えでは、すべての要望を一度に作るよりも、まず最も重要な三つを仕上げて、ユーザーの反応を見ながら調整するのがよいと思います。',
    'それは素晴らしいですね。この結果には本当に驚きました。チームのみなさん、お疲れさまでした。',
    '申し訳ありません、聞き取れませんでした。もう一度お願いできますか。予算は二百八十万円でしたか、それとも三百八十万円でしたか。',
    '来週の水曜日の午後二時半に、三階の会議室に集まりましょう。もし急な変更があれば、グループチャットで連絡してください。',
    'この案は初期費用が高めですが、長い目で見れば保守の手間が減り、拡張もしやすくなると思います。',
    'まず問題の根本原因を整理して、次にいくつかの現実的な解決策を話し合い、最後に担当者と期限を決めましょう。',
    '昨晩データを見たところ、週末にアクセスが急に増えていました。SNS の投稿が影響したのかもしれません。',
    'おっしゃる通りだと思います。ただ、正式にリリースする前に、もう一度テストをして安定性を確認する必要があります。',
    'では、今日の議事録は私がまとめて、明日のお昼までにみなさんへ送ります。漏れがあれば教えてください。',
    'みなさん、お時間とご意見をありがとうございました。次回の会議でまたお会いしましょう。良い一日をお過ごしください。',
  ],
  ko: [
    '여러분 안녕하세요. 오늘 바쁘신 중에도 시간 내 주셔서 감사합니다. 먼저 오늘 안건을 간단히 확인하겠습니다.',
    '지난 분기 매출은 십이 점 오 퍼센트 늘어서 예상보다 훨씬 좋았습니다. 신제품을 예정보다 일찍 출시한 덕분입니다.',
    '이 기능은 언제쯤 전달할 수 있을까요? 일정에 위험이 있다면 먼저 고객에게 알려야 하지 않을까요?',
    '제 생각에는 모든 요구 사항을 한꺼번에 만들기보다, 가장 중요한 세 가지를 먼저 끝내고 사용자 반응을 보며 조정하는 게 좋겠습니다.',
    '정말 좋은 소식이네요! 이 결과는 저도 깜짝 놀랐습니다. 팀 여러분 고생 많으셨습니다.',
    '죄송하지만 잘 못 들었습니다. 한 번 더 말씀해 주시겠어요? 예산이 이천팔백만 원인지 삼천팔백만 원인지 확인하고 싶어서요.',
    '다음 주 수요일 오후 두 시 반에 삼 층 회의실에서 만나요. 갑자기 변경이 생기면 단체 채팅방에 미리 알려 주세요.',
    '이 방안은 처음 비용이 조금 더 들지만, 길게 보면 유지 보수 시간을 많이 줄이고 확장하기도 쉬울 것입니다.',
    '먼저 문제의 근본 원인을 정리하고, 그다음 현실적인 해결책 몇 가지를 논의한 뒤, 마지막으로 담당자와 마감일을 정하겠습니다.',
    '어젯밤에 데이터를 살펴봤는데 주말에 접속량이 갑자기 늘었더라고요. 소셜 미디어에 올라온 글 때문일 수도 있습니다.',
    '말씀하신 의견에 전적으로 동의합니다. 다만 정식 출시 전에 한 번 더 테스트해서 안정성을 확인해야 합니다.',
    '알겠습니다. 오늘 회의록은 제가 정리해서 내일 정오 전에 모두에게 보내겠습니다. 빠진 내용이 있으면 말씀해 주세요.',
    '시간 내 주시고 의견 나눠 주셔서 정말 감사합니다. 다음 회의에서 뵙겠습니다. 좋은 하루 보내세요.',
  ],
  es: [
    'Buenos días a todos. Gracias por sacar tiempo hoy; repasemos rápidamente la agenda de la reunión.',
    'Los ingresos crecieron un doce coma cinco por ciento el trimestre pasado, bastante por encima de lo esperado, sobre todo porque el nuevo producto salió antes.',
    '¿Cuándo podemos entregar realmente esta función? Y si el calendario está en riesgo, ¿no deberíamos hablar primero con el cliente?',
    'Mi opinión es que, en lugar de construirlo todo de una vez, entreguemos las tres piezas más importantes y ajustemos según los comentarios.',
    '¡Qué buena noticia! De verdad, este resultado me ha sorprendido. Gracias a todo el equipo.',
    'Perdón, no lo he oído bien. ¿Puedes repetirlo? Quiero confirmar si el presupuesto es de doscientos ochenta mil o de trescientos ochenta mil.',
    'Nos vemos el próximo miércoles a las dos y media en la sala de reuniones del tercer piso; si hay algún cambio, avisen en el grupo.',
    'Aunque esta opción cuesta más al principio, a la larga nos ahorrará mucho tiempo de mantenimiento y será más fácil de ampliar.',
    'Primero, entendamos la causa raíz; después, hablemos de algunas soluciones viables; y por último, decidamos quién se encarga y para cuándo.',
    'Anoche revisé los datos y vi que el tráfico subió de golpe el fin de semana, probablemente por aquella publicación en redes sociales.',
    'Estoy totalmente de acuerdo, pero antes de salir en producción conviene hacer otra ronda de pruebas para asegurarnos de que todo es estable.',
    'Vale, yo preparo el acta de hoy y la envío antes del mediodía de mañana. Avísenme si me faltó algo.',
    'Muchas gracias a todos por su tiempo y sus aportaciones. Nos vemos en la próxima reunión y que tengan un gran día.',
  ],
};

export function scriptFor(lang: string): string[] {
  if (SCRIPTS[lang]) return SCRIPTS[lang];
  return SCRIPTS[lang.split('-')[0]] ?? SCRIPTS.en;
}

export function consentFor(lang: string): string {
  if (CONSENT_TEXT[lang]) return CONSENT_TEXT[lang];
  return CONSENT_TEXT[lang.split('-')[0]] ?? CONSENT_TEXT.en;
}
