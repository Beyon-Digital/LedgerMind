from __future__ import annotations

import httpx

from application.ports.sms_port import SmsPort
from config.settings import settings


class TwilioAdapter(SmsPort):
    async def send_otp(self, phone: str, otp: str, locale: str = 'en') -> None:
        messages = {
            'en': f'Your LedgerMind OTP is: {otp}. Valid for 10 minutes.',
            'es': f'Tu OTP de LedgerMind es: {otp}. Válido por 10 minutos.',
            'de': f'Ihr LedgerMind OTP ist: {otp}. Gültig für 10 Minuten.',
            'fr': f'Votre OTP LedgerMind est: {otp}. Valide 10 minutes.',
            'hi': f'आपका LedgerMind OTP है: {otp}. 10 मिनट के लिए वैध।',
            'ar': f'رمز OTP الخاص بك في LedgerMind: {otp}. صالح لمدة 10 دقائق.',
        }
        message = messages.get(locale, messages['en'])
        async with httpx.AsyncClient() as client:
            r = await client.post(
                f'https://api.twilio.com/2010-04-01/Accounts/{settings.twilio_account_sid}/Messages.json',
                data={'To': phone, 'From': settings.twilio_from_number, 'Body': message},
                auth=(settings.twilio_account_sid, settings.twilio_auth_token),
                timeout=30,
            )
            r.raise_for_status()
